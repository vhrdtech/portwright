# Bench image for a revision A board

This firmware runs the release firmware's USB, network, boot, settings, and clock code on a Portwright of hardware
revision A (board B153A). The release firmware supports revision B only, and this image does not change that. It is a
test tool, and it can be removed once revision B boards have run the same checks.

Revision A and revision B have the same microcontroller (STM32G0B1CE), the same flash layout, and the same USB wiring
behind a hub. Nearly every pin around power, the Type-C plug, and the header differs. The image therefore contains no
code that drives those pins: every power switch is held off, and every request to use one is refused.

> **Never write a revision B image to this board.** It would drive the wrong pins. In particular, never run
> `pw fw first-flash` while this board is in its ROM bootloader: a bootloader does not report the board revision, so
> `pw` cannot refuse.

## What has run on the board

| Part | State on 27 December 2026 |
|---|---|
| Image 1 | Has run: flashing, the crash loop into the ROM bootloader and back, `check.py run`, and the clock at rest |
| Return to the firmware from before | Has run with 0.38.0 and 0.38.1: the settings and the label are as before |
| Image 2, with the boot page | Has run: `check.py run`, 25 software resets, six power-ups, and the crash loop into the ROM bootloader |
| Crash handlers of the release (commands 4 to 6) | Have run with image 2: see the table below |
| Clock over temperature, one trim step, and time without SOF | Not measured |
| Update that is interrupted (step 10) | Has run with image 2: the boot page refuses the half-written image, and a second write repairs it |

The crash times are from the call to the USB disconnect, and 50 ms of each is the delay before the crash. The old
handlers are those before FW-129 and FW-130.

| Command and crash | New handlers | Old handlers | Record with the new handlers |
|---|---|---|---|
| 4, stack overflow | 0.27 s | 7.87 s, and only `Watchdog` in the record | `Fault`, `HardFault: stack overflow`, `pc` and `lr` 0 |
| 5, panic inside a log line | 0.19 s | 8.23 s | `Panic` |
| 6, HardFault inside a log line | 0.34 s | 8.16 s | `Fault` with the `pc` of the crash |

This image holds every power switch off, so the times do not show that the outputs go off. The cut of plug VBUS by a
lockup of the core is not in this image. Both need a revision B board.

On 23 December, with WireWeaver 0.19.1, a WebSocket call took up to 1.8 s while `ww usb-loopback` ran. A test image with
the fix (WireWeaver SRV-111) answered every call within 0.35 s. The images here contain the fix. On 24
December, image 2 served WebSocket clients beside the USB loopback without a loss; the time per call was not measured.

## What is the same code as in the release

The modules under test are included from `fw/portwright/src` by path, so there is no copy that could fall behind. They
are the USB device with all its functions (WireWeaver, CMSIS-DAP, network, serial port), the network stack with its
start page, the API server, the settings store, the ADC and die temperature code, the log, and the boot word.

A shared crate would be the alternative. The API server is one type over all driver modules, so moving it would mean
rewriting the release firmware for the sake of a test tool. With paths, the release needs only two constants, the
product name and the board revision, which each firmware defines in its own `board.rs`.

The modules that drive pins exist here as stand-ins with the same names. They answer "off" or "refused". The serial
port and `uart[1]` send back what they receive, without a pin. CMSIS-DAP enumerates, but refuses to connect.

## How the tools tell it from a normal Portwright

| Tool | What it shows or does |
|---|---|
| `lsusb -v`, `ww list`, `pw list` | Product name `Portwright bench B153A` |
| `ww info`, `ww call device.board.BOARD` | Revision `A`, firmware version with the pre-release part `bench.b153a` |
| `pw fw update` on this board | Refused: "the board is revision A, and this version works on revision B only" |
| `pw fw update FILE` or `pw fw first-flash` with a bench ELF file | Refused: image 1 has no boot page, image 2 "is a bench image for one board" |
| Other `pw` commands on this board | Reach the board, which refuses everything that needs a pin |

## State of every pin

"Released" means that the pin stays in its reset state (analog, no pull resistor) and that the level comes from the
board. The crash handlers drive the four power pins low again before the reset.

| Pin | Net | State in this image | Result on the board |
|---|---|---|---|
| PA6 | PWR_EN | Output, low | Plug VBUS switch off |
| PD1 | 5V_EN | Output, low | Header 5 V off |
| PA5 | RELAY_EN | Output, low | Relay open |
| PA15 | CC_DA_EN | Output, low | No pull-up on the receptacle's CC lines |
| PA9 | DATA_CUT | Released, 10 kΩ pull-down | Plug data connected to the hub, as after a reset |
| PB2 | SBU_OE | Released, 10 kΩ pull-down | Level shifter off |
| PC15 | SBU_PU_EN | Released, pull-down | SBU pull-ups off |
| PD3 | VSBU_SEL | Released, pull-down | Its default voltage, with nothing connected |
| PA10 | SBU_TO_USB | Read once at the start, then output, low | SBU lines not connected to USB |
| PA0, PB11 | SBU2, SBU2_VT | Analog input for the ADC | Not driven |
| PA1, PB6 to PB9 | SBU1, SBU level shifter | Released | Not driven |
| PB13, PB5 | Plug A2 and B2 | Released | Not driven |
| PD0, PD2 | Plug CC lines | Released, UCPD2 off | No role on the plug |
| PA8, PB15 | Receptacle CC lines | Released, UCPD1 off | The board's fixed 5.1 kΩ resistors ask for power |
| PB1, PB3 | Header IO7 | PB1 analog input, PB3 released | Not driven |
| PA2, PB4, PB12 | Header IO9, IO8, IO10 | Released | Not driven |
| PA3, PA7, PB0 | Receptacle VBUS, button, current | Analog inputs for the ADC | Not driven |
| PC14 | ~PWR_FLT | Released | Not read |
| PC13 | Hub reset | Driven high by the RTC output | Hub runs, also through a reset of the microcontroller |
| PA4 | HUB_I2C_EN | Output, high | Pull-up of the hub's I2C bus on |
| PB10, PB14 | Hub I2C bus | I2C2 | Hub configuration |
| PF0, PF1 | Red and green LED | Output, timer output | The red LED switches without a fade |
| PA11, PA12 | USB | USB | Hub port 1 |
| PA13, PA14 | SWDIO, SWCLK | Reset state, never changed | SWD works in every state |
| PC6, PC7 | Tied to GND and 3.3 V | Released | Never outputs |
| PF2 | NRST | Reset input | Never an output |

Readings of the meter have no meaning on this board, because revision A has other nets on those ADC channels. The die
temperature and the supply voltage of the microcontroller are right.

## Ways back when an image does not start

The hub decides whether you can reach the board over USB. It stays in reset after a power-on until a firmware
configures it, and the microcontroller's USB port sits behind it. The ROM bootloader does not configure the hub, so
after a power-on it runs but the computer cannot see it. A firmware that configured the hub once keeps it running
through every reset until the power goes away.

| Situation | Way back |
|---|---|
| The firmware answers on USB | `ww dfu stm32 flash` reboots it into the ROM bootloader |
| The firmware crashes after it configured the hub | After three failed starts the board goes to the ROM bootloader, visible on USB |
| The firmware hangs | The watchdog resets it after about 8 s, then as above |
| The firmware crashes before it configures the hub | SWD only |
| Image 2 is refused by the boot page after a power-on | SWD only |
| The boot page itself is damaged | SWD only |

Two ways that exist on other boards do not help here. The boot button needs the option bit `nBOOT_SEL` = 0, and
the factory value is 1. Changing it is a bad idea on revision A, because the slide switch holds BOOT0 near its
threshold. The empty check of the microcontroller starts the ROM bootloader when the flash is erased, but after a
power-on the hub hides it.

SWD needs another debug probe: test points TP201 (SWDIO) and TP202 (SWCLK), or the receptacle's SBU2 (SWDIO) and SBU1
(SWCLK). The board needs USB power at the same time.

### What makes writing page 0 unsafe

Page 0 (2 KiB from 0x08000000) holds the vector table of image 1 and the boot page of image 2. Three things make a
write to it unsafe:

- A power loss between the erase and the end of the verification, because only SWD helps afterwards
- Write protection of page 0, swapped banks, or readout protection in the option bytes
- The option bit `BOOT_LOCK` = 1, which disables the ROM bootloader

The run list reads the option bytes first and stops if one of them is wrong. For the same reason there are two images.

| Image | File | Start |
|---|---|---|
| 1, without a boot page | `target/images/1-no-page.bin` | Its own vector table in page 0; it makes the boot page's decisions itself and starts the watchdog |
| 2, with the boot page | `target/images/2-boot-page.bin` | The release's boot page in page 0, then the header and the image as in a release |

Image 1 configures the hub before it goes to the ROM bootloader after a crash loop. The boot page cannot do that. Image
1 therefore runs first, and it proves the hub start, the crash loop, and the update before page 0 holds the boot page.

## Settings and label

The settings and the label live in the last 8 KiB of the flash (from 0x0807E000), in the same place and format as in
firmware 0.38.0. Neither image reaches that area, and `ww dfu stm32 flash` erases only the sectors that it writes. Both
versions read each other's records: firmware 0.38.0 ignores the two settings that it does not know, and keeps them.
This was tested on the host with the settings code of both versions, not on a board.

## Building the images

```sh
just fw-bench-b153a                 # both images and their flash files, then the boot check of image 2
just fw-lint-bench-b153a            # format check and clippy of both
just boot-check FILE                # the boot check alone, for any flash file
```

The boot check runs the boot page of exactly this file on an emulated Cortex-M0+ core. The page must start the image
after every kind of reset, and must refuse it when one bit is wrong. Run it on the file that you are about to flash.

## Commands that only this image has

Registers of the hub that do not exist carry the commands, so the API is the same as in the release.

| Command | What it does |
|---|---|
| `ww call 'debug.hub_write(0xE0, [1])'` | Crashes now and at the next three starts, which ends in the ROM bootloader |
| `ww call 'debug.hub_write(0xE0, [2, N])'` | Sets the trim value HSITRIM to N, at most 2 from its reset value |
| `ww call 'debug.hub_write(0xE0, [3])'` | Starts the release's trim of HSI16 for CAN, until the next reset |
| `ww call 'debug.hub_write(0xE0, [4])'` | Overflows the stack (FW-129) |
| `ww call 'debug.hub_write(0xE0, [5])'` | Panics inside a log line (FW-130) |
| `ww call 'debug.hub_write(0xE0, [6])'` | Causes a HardFault inside a log line (FW-130) |
| `ww call 'debug.hub_read(0xE1, 32)'` | Reads the latest clock record |
| `ww call 'debug.hub_read(0xE2, 32)'` | Reads the last clock record that was taken without USB frames |

A clock record compares the internal 16 MHz oscillator (HSI16) with the 48 MHz oscillator (HSI48). While USB runs, the
clock recovery system (CRS) keeps HSI48 within about 700 ppm of the start-of-frame packets (SOF) of the computer, and
reports the rest. The record contains the mean of that rest. `check.py` adds it, so its `error_ppm` is the error of
HSI16 against the computer. The board makes about one record per second.

The firmware has a build with a Controller Area Network (CAN) interface (FW-36), which trims HSI16 against the same
reference. The bench image contains that trim code unchanged, but not the CAN driver. The trim is off until you start
it. `src/clock.rs` describes the bytes of a clock record, and `check.py clock` decodes them.

## Run list

The commands are for Linux. Run them in this folder, in this order, and stop at the first result that differs. The
whole list takes about 90 minutes, of which 30 minutes are the two clock runs.

Never remove the power while a tool writes to the board.

### 1. Prepare the computer (5 min)

You need `ww` 0.13.0 or later. It talks to the images here and to the firmware 0.38.1 on the board (branch `rev-a`),
which both use link `w2.0`. The API of this firmware is not released yet, so `ww` does not know all its types by itself.
`ww api cache` copies their descriptions from this checkout. Without it, calls fail with "trait not inlined".

```sh
export S=204B319B5431
ww --version
ww api cache ../..
just fw-bench-b153a
```

The last command ends with the boot check of image 2, which must pass. Close every program that uses the board.

### 2. Read the board before the first write (5 min)

```sh
ww dfu reboot -s $S
ww dfu stm32 list
ww dfu stm32 read 0x1FFF7800 0x80 -o options.bin -s $S
uv run check.py options options.bin
ww dfu stm32 read 0x08000000 0x80000 -o before.bin -s $S
ww dfu stm32 read 0x0807E000 0x2000 -o settings-before.bin -s $S
```

| Expected | Otherwise |
|---|---|
| `list` shows one bootloader with the serial number | Unplug the board and plug it in: 0.38.1 starts again |
| `check.py` prints `GO` and `FLASH_OPTR 0xfffffeaa` | Stop. Nothing was written, and a power cycle starts 0.38.1 |
| `before.bin` has 524,288 bytes | Stop. This file is the exact way back |

### 3. Write image 1 and test the way into the bootloader (5 min)

```sh
ww dfu stm32 flash target/images/1-no-page.bin --wait 10 --follow -s $S
ww info -s $S
ww call 'debug.hub_write(0xE0, [1])' -s $S
ww dfu stm32 list
ww dfu stm32 flash target/images/1-no-page.bin --wait 10 --follow -s $S
ww call device.last_reset.last_reset -s $S
```

The crash loop comes first, because it is the way back for everything after it. The board crashes, starts three more
times, and is in the ROM bootloader within about 30 s. The second `flash` command shows that the bootloader accepts a
write in that state. If the board does not appear in `list`, unplug it and plug it in: a power cycle ends the crash
loop, and image 1 starts again.

Then unplug the board for 5 s and plug it in, five times (hand on the cable). It must enumerate each time:

```sh
ww call hub.state -s $S
```

The phase is `Attached`. One recovery shortly after a cold start is normal on this board.

### 4. Run the automatic checks (1 min)

```sh
uv run check.py run --serial $S
```

The script needs a network connection on the board's interface. NetworkManager makes one by itself. The script checks:

- The USB device: product name, six interfaces, the Linux drivers for the network and the serial port, and the hub
- The API: board revision and hub state
- The die temperature
- The clock: ten seconds of records with their mean and noise
- The serial port: 16 KiB of random data back unchanged at two baud rates
- The network: address, start page, and the refusal of five wrong requests
- USB and WebSocket side by side: the USB loopback under full load while WebSocket clients connect and call

### 5. Check the network by hand (10 min)

```sh
IF=$(basename /sys/bus/usb/devices/*/*/net/enx02*)
ip -4 addr show "$IF"
ip route
resolvectl status "$IF"
ADDR=$(ip -4 -o addr show "$IF" | sed -E 's/.* (10\.[0-9]+\.[0-9]+)\.2\/.*/\1.1/')
curl -i "http://$ADDR/"
ww --websocket "ws://$ADDR/ww" call hub.state
```

| Check | Expected |
|---|---|
| `ip addr` | `10.x.y.2/30` |
| `ip route`, `resolvectl` | No default route and no DNS server from the board |
| `curl` | `200` and the start page |
| Start page in Chromium and Firefox | Opens, with the title "Portwright" |
| Unplug and plug in during `ping $ADDR` | Answers again after a few seconds (hand on the cable) |

### 6. Check the serial port by hand (2 min)

```sh
picocom -b 115200 /dev/serial/by-id/*bench_B153A*
```

What you type comes back, because the port is a loopback in software. Leave with Ctrl-A, Ctrl-X.

### 7. Measure the clock (35 min)

Start with a board that was unplugged for ten minutes, so that the first run sees the whole warm-up. The second command
then runs on the untouched clock, and the last one starts the release's trim.

```sh
uv run check.py clock --serial $S --seconds 900 -o untrimmed.csv
uv run check.py steps --serial $S
uv run check.py clock --serial $S --release-trim --seconds 900 -o trimmed.csv
```

| Question | How |
|---|---|
| Offset and noise | The summary of the first run, or `check.py run` |
| Noise of the trim's own readings | `reading_noise_ppm`: the trim averages 16 of them, so 300 ppm become 75 ppm |
| Drift over temperature | `error_ppm` against `temperature_c` in `untrimmed.csv`; `hsi_trim` never changes there |
| Step size | `check.py steps`: 0.2 % to 0.4 % per step is the datasheet's range |
| Does the trim hold its bound | The last run passes when the error stays within 2,500 ppm while `trim_state` is `locked`. Records with a step in them do not count |
| Without SOF | Suspend the computer for 30 s with `systemctl suspend`, wake it, and read `ww call 'debug.hub_read(0xE2, 32)' -s $S` |

The bound of the CAN clock is 4,500 ppm (0.45 %), and `portwright_board/src/can/tolerance.rs` lists its parts. This
measurement checks the error against the computer's frames, but not the error of the computer itself. Warm air on
the board during the last run makes the trim take steps, which shows more than a board at rest.

USB runs from HSI48, so a change of HSITRIM does not disturb the connection. The image also makes a record without SOF
before the computer enumerates it. A port that loses its power in suspend leaves only that one. To end the trim, unplug
the board.

### 8. Check the settings and the LEDs (3 min)

```sh
ww call 'device.settings.meter_window = q!("5 ms")' -s $S
ww call 'leds.identify(3)' -s $S
```

Both LEDs blink for about 3 s. Unplug the board, plug it in (hand on the cable), and read the setting:

```sh
ww call device.settings.meter_window -s $S
ww call device.label.name -s $S
```

The setting has the new value, and the label is the one from before.

### 9. Write image 2 (10 min)

Connect the board to a USB-A port with an A-to-C cable. The boot page of revision B puts its own resistors on the
receptacle's CC lines, next to the fixed ones of revision A. A Type-C port may then not switch its power on, but a USB-A
port always supplies it.

```sh
just boot-check fw/bench_b153a/target/images/2-boot-page.bin
ww dfu stm32 flash target/images/2-boot-page.bin --wait 10 --follow -s $S
ww call device.boot_page -s $S
uv run check.py run --serial $S
```

Go on only when the first command passes. The power must stay on until `--follow` shows the board. Then unplug it and
plug it in five times (hand on the cable), and repeat the crash loop of step 3 with the file of image 2. This time the
boot page counts the failed starts, and the hub still runs from the start before them.

### 10. Interrupt an update (5 min)

This test writes only the part behind the boot page, so page 0 is never erased. The power must stay on until the last
command has finished.

```sh
tail -c +2049 target/images/2-boot-page.bin > update.bin
timeout -s KILL 5 ww dfu stm32 flash update.bin --addr 0x08000800 --wait 10 -s $S
ww dfu stm32 list
ww dfu stm32 flash update.bin --addr 0x08000800 --wait 10 --follow -s $S
```

After the kill the board is still in the ROM bootloader, and the second `flash` command repairs it. If the first one
finishes within 5 s, repeat it with a shorter time.

The test shows that the bootloader accepts a new write after a lost connection. A power cut during an update must not
be tested on revision A: the boot page would send the board to a bootloader that the hub hides. That test, and the
update order of `pw fw update`, need a revision B board.

### 11. Return to firmware 0.38.1 (3 min)

```sh
ww dfu stm32 read 0x0807E000 0x2000 -o settings-after.bin -s $S
ww dfu stm32 flash before.bin --wait 10 -s $S
ww list
```

`ww list` shows the product name `Portwright` again.

`before.bin` is the whole flash from step 2, so it also restores the settings of that moment. To keep the settings
that changed since, write the ELF file of firmware 0.38.1 instead, built from the branch `rev-a`.

After either image, firmware 0.38.1 goes back to the ROM bootloader once, because it reads the boot word of the newer
firmware as a request for it. It clears the word on the way, so the next start works. If `ww list` does not show the
board and `ww dfu stm32 list` does, write the settings again and leave the bootloader. This takes about 1 s and does not
touch page 0:

```sh
tail -c 8192 before.bin > settings-before.bin
ww dfu stm32 flash settings-before.bin --addr 0x0807E000 --leave-addr 0x08000000 --wait 10 -s $S
ww list
```

### If every `ww dfu stm32` command fails

The ROM bootloader stays in its error state after a read of an address that it does not allow, e.g., 0x4000B100, and
then refuses every later command. Read only the addresses in this list. The DFU request `CLRSTATUS` ends the error
state, but `ww` does not send it when it opens the device. Do not unplug the board while page 0 is erased.

## What is worth repeating on other systems

| System | Worth repeating | Why |
|---|---|---|
| Windows 10 and 11 | Enumeration, the network driver, the start page, the COM port, `ww info` | Windows picks its own drivers for the network and serial functions |
| macOS | The same | It has its own network driver |
| Android phone (USB-C) | Enumeration, the start page in Chrome | Phones differ in how they handle a network without internet access |
| reMarkable tablet | Enumeration, the address, `curl` over SSH | A small Linux system without NetworkManager |

A phone or a tablet supplies the board from its battery. The board switches no load, so its own consumption is all.

## Features this board can and cannot test

The entries are those of [FEATURES.md](../../FEATURES.md) that are built but not tested on a revision B board. A pass
here does not replace the test on revision B, but it finds faults in the shared code earlier.

| Runs unchanged here | Entries |
|---|---|
| USB functions, network, and serial port | FW-66, API-20 (without the line itself), API-21 |
| Boot page, crash count, interrupted update | FW-104, FW-45, FW-100 (the bootloader side) |
| WireWeaver transport and API types | FW-105, API-64, API-65, API-66, API-81 |
| Settings, device time, clock, temperature | API-19, API-57, FW-75, FW-106, FW-36 (the clock trim only) |
| LEDs and hub state | FW-44, API-17 (without the pins of revision B) |
| Refusals with their reasons | API-73 |

| Needs a revision B board | Entries |
|---|---|
| Power switch, guard, meter, and trip delay | FW-9, FW-10, FW-71, FW-74, FW-76, FW-88, FW-89, FW-113, FW-114, API-12 |
| I/O expander, header, and I/O voltage | FW-92, FW-96, FW-97, FW-98, FW-116, API-18, API-67, API-83 |
| Power Delivery and the plug's CC lines | FW-102, FW-103, FW-109, API-11 |
| Plug UART, SBU lines, and SWD | FW-60, FW-77, FW-81, FW-90, FW-110, FW-112, API-14, API-16, API-70, API-79 |

### The trip delay as a second step

The trip delay (FW-114) could run on revision A, but this image does not contain it. The logic is shared, and
revision A has a current sensor and a power switch of its own. Four things differ:

- The switch is on PA6, not on PB13, so the hardware cut of revision B does not exist.
- The switch limits at about 5.5 A (R605 = 14.5 kΩ).
- The current sensor (5 mΩ, gain 50, 1.65 V reference) covers about ±6.6 A, so 0.3 A is only 75 mV.
- The plug voltage has no divider at the pin that the release reads.

It is worth building only as an image of its own that may switch plug VBUS, with a load of at most 0.5 A. It would show
the timing of the delay. It would not test the switch, the cut, or the calibration of revision B, so a revision B
board is the better place if one arrives soon.
