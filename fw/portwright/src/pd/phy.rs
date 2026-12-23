//! The UCPD driver of both PD ports (FW-58): one type for UCPD1 and UCPD2, the port a value and not a type parameter,
//! so usbpd's engines and the policy managers on top are compiled once. Registers as RM0444 Rev 6 chapter 38 gives
//! them; the line timing as embassy's driver sets it (HSI16 / 2, half-bit / 13, TRANSWIN 8, IFRGAP 17).
//!
//! Beyond embassy's `ucpd` driver it:
//!
//! - receives every SOP* and both resets (RXORDSETEN 0x7F). embassy's sets the debug SOPs one bit low, on Cable
//!   Reset's bit 4 (RM0444 38.8.1: bit 4 Cable Reset, bit 5 SOP'_Debug, bit 6 SOP''_Debug);
//! - tells a received Cable Reset (RXORDSET 0x5, RM0444 38.8.10) from a Hard Reset, where embassy's reports both as
//!   a Hard Reset, and refuses the SOP extensions instead of `unreachable!()`;
//! - changes IMR from the task in a critical section, since [`InterruptHandler`] changes it too;
//! - never disables the `USB_UCPD1_2` vector, which is USB's as well.
//!
//! ES0548 Rev 4 2.17.1, "TXHRST upon write data underflow corrupting the CRC of the next packet" (all revisions):
//! the workaround is "Use DMA (TXDMAEN) rather than software writing to UCPD_TXDR", which [`PdPhy::transmit`] does.
//! 2.17.2 (an ordered set with several errors in one K-code is reported as invalid) and 2.17.3 (transmitter high
//! level down to 1.04 V at low temperature) have no workaround and need none.
//!
//! The receive DMA runs only inside [`PdPhy::receive`], as in embassy's: a message that ends while nobody receives is
//! lost (FW-62, why the PD task runs on an interrupt executor of its own).

use core::future::poll_fn;
use core::marker::PhantomData;
use core::task::Poll;

use cnt::cnt;
use embassy_stm32::dma::{self, Channel, Request, TransferOptions};
use embassy_stm32::interrupt::typelevel::{Binding, Handler, USB_UCPD1_2};
use embassy_stm32::pac;
use embassy_stm32::pac::ucpd::Ucpd as Regs;
use embassy_stm32::pac::ucpd::vals::{
    Anamode, Ccenable, Phyccsel, PscUsbpdclk, Rxordset, Txmode, TypecVstateCc,
};
use embassy_stm32::ucpd::{RxDma, TxDma};
use embassy_stm32::{Peri, peripherals};
use embassy_sync::waitqueue::AtomicWaker;
use portwright_board::pd::{Port, Rp, Sop};

/// Ordered sets the receiver detects (RXORDSETEN, RM0444 38.8.1): SOP, SOP', SOP'', Hard Reset, Cable Reset,
/// SOP'_Debug, SOP''_Debug; not the two extensions.
const RX_ORDERED_SETS: u16 = 0x7F;

static WAKERS: [AtomicWaker; 2] = [AtomicWaker::new(), AtomicWaker::new()];

const fn regs(port: Port) -> Regs {
    match port {
        Port::Plug => pac::UCPD2,
        Port::Host => pac::UCPD1,
    }
}

fn clock_on(port: Port) -> bool {
    let r = pac::RCC.apbenr1().read();
    match port {
        Port::Plug => r.ucpd2en(),
        Port::Host => r.ucpd1en(),
    }
}

/// Either port is sending a packet: its half-bit clock is HSI16's, which must not step meanwhile (`src/can/trim.rs`).
#[cfg(feature = "can")]
pub fn transmits() -> bool {
    [Port::Plug, Port::Host]
        .into_iter()
        .any(|port| clock_on(port) && regs(port).cr().read().txsend())
}

/// The UCPD part of the shared `USB_UCPD1_2` vector, bound beside USB's handler: masks what fired and wakes the
/// port's task, which clears the flags and unmasks again.
pub struct InterruptHandler;

impl Handler<USB_UCPD1_2> for InterruptHandler {
    unsafe fn on_interrupt() {
        for port in Port::ALL {
            // a port without its clock reads all zero and raised nothing
            if clock_on(port) {
                on_interrupt(port);
            }
        }
    }
}

fn on_interrupt(port: Port) {
    let r = regs(port);
    let sr = r.sr().read();
    let imr = r.imr().read();
    // IMR's enables sit at their SR flags' positions (RM0444 38.8.4): nothing of this port's, the vector was USB's
    if sr.0 & imr.0 == 0 {
        return;
    }
    if sr.typecevt1() || sr.typecevt2() {
        r.icr().write(|w| {
            w.set_typecevt1cf(true);
            w.set_typecevt2cf(true);
        });
    }
    let mut masked = imr;
    if sr.rxhrstdet() {
        masked.set_rxhrstdetie(false);
    }
    if sr.rxmsgend() {
        masked.set_rxmsgendie(false);
    }
    if sr.rxorddet() {
        masked.set_rxorddetie(false);
    }
    if sr.txmsgdisc() || sr.txmsgsent() {
        masked.set_txmsgdiscie(false);
        masked.set_txmsgsentie(false);
    }
    if sr.hrstdisc() || sr.hrstsent() {
        masked.set_hrstdiscie(false);
        masked.set_hrstsentie(false);
    }
    if masked != imr {
        r.imr().write_value(masked);
    }
    WAKERS[port.index()].wake();
}

/// IMR changes from a task: the handler changes it too, so never a read-modify-write it can cut in two.
fn imr(port: Port, f: impl FnOnce(&mut pac::ucpd::regs::Imr)) {
    critical_section::with(|_| regs(port).imr().modify(f));
}

/// Runs `f` when dropped: undoes what a cancelled future left behind.
struct OnDrop<F: FnMut()>(F);

impl<F: FnMut()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        (self.0)()
    }
}

/// A UCPD of this chip and the port it serves.
pub trait Instance: embassy_stm32::ucpd::Instance {
    const PORT: Port;
}

impl Instance for peripherals::UCPD1 {
    const PORT: Port = Port::Host;
}

impl Instance for peripherals::UCPD2 {
    const PORT: Port = Port::Plug;
}

/// A DMA channel with the UCPD request it serves.
pub struct Dma<'d> {
    channel: Channel<'d>,
    request: Request,
}

impl Dma<'_> {
    fn reborrow(&mut self) -> Dma<'_> {
        Dma {
            channel: self.channel.reborrow(),
            request: self.request,
        }
    }
}

/// One PD port: a UCPD and its two DMA channels, the same type for UCPD1 and UCPD2, so everything above it is
/// compiled once. Off until [`PdPort::on`].
pub struct PdPort<'d> {
    port: Port,
    rx: Dma<'d>,
    tx: Dma<'d>,
}

impl<'d> PdPort<'d> {
    /// The port of `_ucpd`, with its receive and transmit DMA channels.
    pub fn new<T: Instance, R: RxDma<T>, X: TxDma<T>>(
        _ucpd: Peri<'d, T>,
        rx: Peri<'d, R>,
        tx: Peri<'d, X>,
        irqs: impl Binding<USB_UCPD1_2, InterruptHandler>
        + Binding<R::Interrupt, dma::InterruptHandler<R>>
        + Binding<X::Interrupt, dma::InterruptHandler<X>>
        + 'd,
    ) -> Self {
        // the request numbers, after the remap as embassy's drivers do it
        rx.remap();
        tx.remap();
        let (rx_request, tx_request) = (rx.request(), tx.request());
        Self {
            port: T::PORT,
            rx: Dma {
                channel: Channel::new(rx, irqs),
                request: rx_request,
            },
            tx: Dma {
                channel: Channel::new(tx, irqs),
                request: tx_request,
            },
        }
    }

    /// The port this is.
    pub fn port(&self) -> Port {
        self.port
    }

    /// Clock, line timing and receiver on, until the [`Ucpd`] drops; its CC PHY is off until [`Ucpd::source`].
    /// The caller has the port's CC pins analog. The DMA channels go to [`Ucpd::pd`].
    pub fn on(&mut self) -> (Ucpd<'_>, Dma<'_>, Dma<'_>) {
        let port = self.port;
        critical_section::with(|_| {
            pac::RCC.apbenr1().modify(|w| match port {
                Port::Plug => w.set_ucpd2en(true),
                Port::Host => w.set_ucpd1en(true),
            });
            // read back, so the clock is on before the first access
            let _ = pac::RCC.apbenr1().read();
        });
        (Ucpd::start(port), self.rx.reborrow(), self.tx.reborrow())
    }
}

/// A UCPD that is on; its CC PHY. The PD PHY borrows it ([`Ucpd::pd`]), so the CC lines can be watched while the
/// policy engine runs.
pub struct Ucpd<'a> {
    port: Port,
    /// Borrows its [`PdPort`]: one `Ucpd` per port at a time.
    _on: PhantomData<&'a mut ()>,
}

impl Ucpd<'_> {
    fn start(port: Port) -> Self {
        let r = regs(port);
        // CFGR1 takes writes only while UCPDEN is 0
        r.cfgr1().write(|w| w.set_ucpden(false));
        r.cfgr1().write(|w| {
            w.set_psc_usbpdclk(PscUsbpdclk::Div2);
            w.set_hbitclkdiv(13 - 1);
            w.set_transwin(8 - 1);
            w.set_ifrgap(17 - 1);
            w.set_rxordseten(RX_ORDERED_SETS);
            w.set_txdmaen(true);
            w.set_rxdmaen(true);
        });
        r.cfgr1().modify(|w| w.set_ucpden(true));
        r.icr().write(|w| {
            w.set_txmsgdisccf(true);
            w.set_txmsgsentcf(true);
            w.set_txmsgabtcf(true);
            w.set_hrstdisccf(true);
            w.set_hrstsentcf(true);
            w.set_txundcf(true);
            w.set_rxorddetcf(true);
            w.set_rxhrstdetcf(true);
            w.set_rxovrcf(true);
            w.set_rxmsgendcf(true);
            w.set_typecevt1cf(true);
            w.set_typecevt2cf(true);
        });
        Self {
            port,
            _on: PhantomData,
        }
    }

    /// `rp` on one CC line, the other's PHY off: a source with one CC line, as the plug has (its other CC is the
    /// VCONN contact). `cc2`: the line is CC2, else CC1.
    pub fn source(&self, rp: Rp, cc2: bool) {
        regs(self.port).cr().modify(|w| {
            w.set_anamode(Anamode::Source);
            w.set_anasubmode(match rp {
                Rp::DefaultUsb => 1,
                Rp::A1_5 => 2,
                Rp::A3_0 => 3,
            });
            w.set_ccenable(if cc2 { Ccenable::Cc2 } else { Ccenable::Cc1 });
        });
        self.strobe();
    }

    /// Rd on one CC line, the other's PHY off, as [`Ucpd::source`].
    pub fn sink(&self, cc2: bool) {
        regs(self.port).cr().modify(|w| {
            w.set_anamode(Anamode::Sink);
            w.set_anasubmode(0);
            w.set_ccenable(if cc2 { Ccenable::Cc2 } else { Ccenable::Cc1 });
        });
        self.strobe();
    }

    fn strobe(&self) {
        // the strobe hands the CC pins from the dead-battery pull-down to UCPD_CR (RM0444 8.1.1), once CR is set
        critical_section::with(|_| {
            pac::SYSCFG.cfgr1().modify(|w| match self.port {
                Port::Plug => w.set_ucpd2_strobe(true),
                Port::Host => w.set_ucpd1_strobe(true),
            })
        });
    }

    /// The voltage ranges of CC1 and CC2.
    pub fn vstate(&self) -> (TypecVstateCc, TypecVstateCc) {
        let sr = regs(self.port).sr().read();
        (sr.typec_vstate_cc1(), sr.typec_vstate_cc2())
    }

    /// Waits until either CC line changes its range.
    pub async fn wait_for_vstate_change(&self) -> (TypecVstateCc, TypecVstateCc) {
        let port = self.port;
        let enable = move |on: bool| {
            imr(port, |w| {
                w.set_typecevt1ie(on);
                w.set_typecevt2ie(on);
            })
        };
        let _off = OnDrop(|| enable(false));
        let before = self.vstate();
        poll_fn(|cx| {
            let now = self.vstate();
            if now != before {
                Poll::Ready(now)
            } else {
                WAKERS[port.index()].register(cx.waker());
                enable(true);
                Poll::Pending
            }
        })
        .await
    }

    /// The PD PHY on `cc`, receiving until dropped.
    pub fn pd<'a>(&'a self, rx: Dma<'a>, tx: Dma<'a>, cc: Phyccsel) -> PdPhy<'a> {
        let r = regs(self.port);
        r.cr().modify(|w| w.set_phyccsel(cc));
        imr(self.port, |w| w.set_rxhrstdetie(true));
        r.cr().modify(|w| w.set_phyrxen(true));
        PdPhy { ucpd: self, rx, tx }
    }
}

impl Drop for Ucpd<'_> {
    fn drop(&mut self) {
        let r = regs(self.port);
        imr(self.port, |w| w.0 = 0);
        r.cr().modify(|w| {
            w.set_cc1tcdis(true);
            w.set_cc2tcdis(true);
            w.set_ccenable(Ccenable::Disabled);
            w.set_phyrxen(false);
        });
        r.cfgr1().modify(|w| w.set_ucpden(false));
        critical_section::with(|_| {
            pac::RCC.apbenr1().modify(|w| match self.port {
                Port::Plug => w.set_ucpd2en(false),
                Port::Host => w.set_ucpd1en(false),
            })
        });
    }
}

/// Why a receive ended without a message.
#[derive(Copy, Clone, PartialEq, Eq, defmt::Format)]
pub enum RxError {
    /// A bad CRC or a cut message (RXERR).
    Crc,
    /// More than the buffer holds, or the DMA fell behind (RXOVR).
    Overrun,
    /// An ordered set the receiver doesn't take (an SOP extension).
    OrderedSet,
    HardReset,
    CableReset,
}

/// Why a transmission didn't go out.
#[derive(Copy, Clone, PartialEq, Eq, defmt::Format)]
pub enum TxError {
    /// The line was busy (a receive) or noisy.
    Discarded,
    /// A Hard Reset came in meanwhile.
    HardReset,
}

/// The longest payload TXPAYSZ takes, bytes (10 bits, RM0444 38.8.8).
const TX_PAYLOAD_MAX: u16 = 0x3FF;

/// TX_ORDSETR of an SOP* (RM0444 38.8.7): four K-codes, the first in the low bits, as embassy's driver has them.
const fn tx_ordered_set(sop: Sop) -> u32 {
    match sop {
        Sop::Sop => 0b10001_11000_11000_11000,
        Sop::SopPrime => 0b00110_00110_11000_11000,
        Sop::SopDoublePrime => 0b00110_11000_00110_11000,
        Sop::SopPrimeDebug => 0b00110_11001_11001_11000,
        Sop::SopDoublePrimeDebug => 0b10001_00110_11001_11000,
    }
}

/// A Hard Reset seen in SR, its flag cleared.
fn hard_reset_seen(r: Regs) -> bool {
    if !r.sr().read().rxhrstdet() {
        return false;
    }
    r.icr().write(|w| w.set_rxhrstdetcf(true));
    true
}

/// Watches for the next Hard Reset again, after one was taken.
fn rearm_hard_reset(port: Port) {
    imr(port, |w| w.set_rxhrstdetie(true));
}

/// Waits for the end of the transmission under way.
async fn wait_tx_done(port: Port) -> Result<(), TxError> {
    let r = regs(port);
    let enable = move |on: bool| {
        imr(port, |w| {
            w.set_txmsgdiscie(on);
            w.set_txmsgsentie(on);
        })
    };
    let _off = OnDrop(|| enable(false));
    poll_fn(|cx| {
        if hard_reset_seen(r) {
            rearm_hard_reset(port);
            return Poll::Ready(Err(TxError::HardReset));
        }
        let sr = r.sr().read();
        if sr.txmsgdisc() {
            Poll::Ready(Err(TxError::Discarded))
        } else if sr.txmsgsent() {
            Poll::Ready(Ok(()))
        } else {
            WAKERS[port.index()].register(cx.waker());
            enable(true);
            Poll::Pending
        }
    })
    .await
}

/// The PD message PHY of a [`Ucpd`].
pub struct PdPhy<'a> {
    ucpd: &'a Ucpd<'a>,
    rx: Dma<'a>,
    tx: Dma<'a>,
}

impl PdPhy<'_> {
    /// The port this is.
    pub fn port(&self) -> Port {
        self.ucpd.port
    }

    /// The next message into `buf`: its SOP and length.
    pub async fn receive(&mut self, buf: &mut [u8]) -> Result<(Sop, usize), RxError> {
        let port = self.ucpd.port;
        let r = regs(port);
        let buf_len = buf.len();
        // Safety: RXDR is the receive register of this UCPD, `buf` outlives the transfer, which ends when it drops
        let mut dma = unsafe {
            self.rx.channel.read(
                self.rx.request,
                r.rxdr().as_ptr() as *mut u8,
                buf,
                TransferOptions::default(),
            )
        };
        let _off = OnDrop(|| {
            imr(port, |w| {
                w.set_rxmsgendie(false);
                w.set_rxorddetie(false);
            });
            r.icr().write(|w| {
                w.set_rxorddetcf(true);
                w.set_rxovrcf(true);
                w.set_rxmsgendcf(true);
            });
        });
        let mut len = 0;
        poll_fn(|cx| {
            if hard_reset_seen(r) {
                dma.request_pause();
                rearm_hard_reset(port);
                return Poll::Ready(Err(RxError::HardReset));
            }
            let sr = r.sr().read();
            if sr.rxorddet() {
                // every SOP raises it too: cleared, so its interrupt doesn't fire again until the next ordered set
                r.icr().write(|w| w.set_rxorddetcf(true));
                if r.rx_ordsetr().read().rxordset() == Rxordset::CableReset {
                    dma.request_pause();
                    return Poll::Ready(Err(RxError::CableReset));
                }
            }
            if sr.rxmsgend() {
                dma.request_pause();
                len = usize::from(r.rx_payszr().read().rxpaysz());
                return Poll::Ready(if sr.rxovr() {
                    Err(RxError::Overrun)
                } else if sr.rxerr() {
                    Err(RxError::Crc)
                } else {
                    Ok(())
                });
            }
            WAKERS[port.index()].register(cx.waker());
            imr(port, |w| {
                w.set_rxmsgendie(true);
                w.set_rxorddetie(true);
            });
            Poll::Pending
        })
        .await?;
        // the last byte fetched by the DMA: it is behind RXMSGEND by at most a bus cycle
        while r.sr().read().rxne() {
            if dma.get_remaining_transfers() == 0 {
                return Err(RxError::Overrun);
            }
        }
        let sop = match r.rx_ordsetr().read().rxordset() {
            Rxordset::Sop => Sop::Sop,
            Rxordset::SopPrime => Sop::SopPrime,
            Rxordset::SopDoublePrime => Sop::SopDoublePrime,
            Rxordset::SopPrimeDebug => Sop::SopPrimeDebug,
            Rxordset::SopDoublePrimeDebug => Sop::SopDoublePrimeDebug,
            Rxordset::CableReset => return Err(RxError::CableReset),
            _ => return Err(RxError::OrderedSet),
        };
        if len > buf_len {
            return Err(RxError::Overrun);
        }
        Ok((sop, len))
    }

    /// Sends `data` with `sop`, by DMA (ES0548 2.17.1).
    pub async fn transmit(&mut self, sop: Sop, data: &[u8]) -> Result<(), TxError> {
        let port = self.ucpd.port;
        let r = regs(port);
        let Some(len) = u16::try_from(data.len())
            .ok()
            .filter(|&n| n <= TX_PAYLOAD_MAX)
        else {
            cnt!(pd_tx_too_long: u32, warn);
            return Err(TxError::Discarded);
        };
        // a transmission dropped before its end still runs: there is no abort, so wait for it
        if r.cr().read().txsend()
            && let Err(TxError::HardReset) = wait_tx_done(port).await
        {
            return Err(TxError::HardReset);
        }
        r.icr().write(|w| {
            w.set_txmsgdisccf(true);
            w.set_txmsgsentcf(true);
        });
        r.tx_ordsetr()
            .write(|w| w.set_txordset(tx_ordered_set(sop)));
        // Safety: TXDR is the transmit register of this UCPD, `data` outlives the transfer, which ends when it drops
        let _dma = unsafe {
            self.tx.channel.write(
                self.tx.request,
                data,
                r.txdr().as_ptr() as *mut u8,
                TransferOptions::default(),
            )
        };
        r.tx_payszr().write(|w| w.set_txpaysz(len));
        r.cr().modify(|w| {
            w.set_txmode(Txmode::Packet);
            w.set_txsend(true);
        });
        wait_tx_done(port).await
    }

    /// Sends a Hard Reset.
    pub async fn transmit_hard_reset(&mut self) -> Result<(), TxError> {
        let port = self.ucpd.port;
        let r = regs(port);
        r.icr().write(|w| {
            w.set_hrstdisccf(true);
            w.set_hrstsentcf(true);
        });
        r.cr().modify(|w| w.set_txhrst(true));
        let enable = move |on: bool| {
            imr(port, |w| {
                w.set_hrstdiscie(on);
                w.set_hrstsentie(on);
            })
        };
        let _off = OnDrop(|| enable(false));
        poll_fn(|cx| {
            if hard_reset_seen(r) {
                rearm_hard_reset(port);
                return Poll::Ready(Err(TxError::HardReset));
            }
            let sr = r.sr().read();
            if sr.hrstdisc() {
                Poll::Ready(Err(TxError::Discarded))
            } else if sr.hrstsent() {
                Poll::Ready(Ok(()))
            } else {
                WAKERS[port.index()].register(cx.waker());
                enable(true);
                Poll::Pending
            }
        })
        .await
    }
}

impl Drop for PdPhy<'_> {
    fn drop(&mut self) {
        regs(self.ucpd.port).cr().modify(|w| w.set_phyrxen(false));
    }
}
