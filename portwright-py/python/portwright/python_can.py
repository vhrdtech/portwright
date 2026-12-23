"""The python-can interface `portwright`: the dongle's CAN ports behind `can.Bus`.

    import can

    with can.Bus(interface="portwright", channel="plug", bitrate=500_000) as bus:
        bus.send(can.Message(arbitration_id=0x123, data=[1, 2], is_extended_id=False), timeout=1)
        print(bus.recv(timeout=1))

`pip install portwright[can]` brings python-can, which finds the interface by itself.
"""

import threading
import time

import can

import portwright

CHANNELS = ("plug", "header")
_ID_BITS = {False: 0x7FF, True: 0x1FFF_FFFF}
_STATES = {"passive": can.BusState.PASSIVE, "bus-off": can.BusState.ERROR}


class PortwrightBus(can.BusABC):
    """A CAN port of a Portwright dongle as a python-can bus.

    :param channel: `"plug"` (SBU1, SBU2) or `"header"` (H0, H3).
    :param can_filters: applied in the dongle, or here when they are too many for it.
    :param bitrate: bit/s, of the arbitration phase with CAN FD.
    :param fd: CAN FD, with the data phase at `data_bitrate`.
    :param sample_point: in percent of the bit; `data_sample_point` is the one of the data phase.
    :param listen_only: receive only, without acknowledging.
    :param receive_own_messages: not supported: the port never hears itself outside a loopback.
    :param one_shot: send each frame once, acknowledged or not.
    :param device: which dongle, as `portwright.open()` takes it.
    :param dongle: an open `portwright.Dongle` to use, which stays open after `shutdown()`. Both channels of one dongle
        need it, as a dongle is opened once.
    """

    def __init__(
        self,
        channel="plug",
        can_filters=None,
        *,
        bitrate=500_000,
        fd=False,
        data_bitrate=2_000_000,
        sample_point=80.0,
        data_sample_point=80.0,
        listen_only=None,
        receive_own_messages=False,
        one_shot=False,
        device=None,
        dongle=None,
        **kwargs,
    ):
        # shutdown() runs also on a bus that never came up
        self._bus = None
        self._own_dongle = None
        self._is_shutdown = True
        if channel not in CHANNELS:
            raise ValueError(f'channel "plug" or "header", not {channel!r}')
        if receive_own_messages:
            raise ValueError("receive_own_messages is not supported")
        self.channel_info = f"Portwright {channel}"
        self._channel = channel
        self._listen_only = bool(listen_only)
        self._can_protocol = can.CanProtocol.CAN_FD if fd else can.CanProtocol.CAN_20
        self._sending = threading.Lock()
        self._clock_offset = None
        self._filtered_there = False
        try:
            if dongle is None:
                dongle = self._own_dongle = portwright.open(device)
            self._port = getattr(dongle.can, channel)
            self._bus = self._port.open(
                bitrate,
                data_bitrate=data_bitrate if fd else None,
                sample_point=float(sample_point),
                data_sample_point=float(data_sample_point),
                mode="listen-only" if listen_only else "normal",
                one_shot=one_shot,
            )
        except portwright.Error as e:
            self._release()
            raise can.CanInitializationError(str(e)) from e
        super().__init__(channel=channel, can_filters=can_filters, **kwargs)

    def _apply_filters(self, filters):
        texts = [text for f in filters or () for text in _filter_texts(f)]
        try:
            self._port.set_filters(texts)
            self._filtered_there = True
        except (portwright.DeviceError, ValueError):
            # more than the port has room for: python-can filters what it receives
            self._port.set_filters([])
            self._filtered_there = False

    def _recv_internal(self, timeout):
        try:
            frame = self._bus.recv(timeout)
        except portwright.Error as e:
            raise can.CanOperationError(str(e)) from e
        if frame is None:
            return None, False
        message = can.Message(
            timestamp=self._timestamp(frame.t),
            arbitration_id=frame.id,
            is_extended_id=frame.extended,
            is_remote_frame=frame.remote,
            channel=self._channel,
            dlc=frame.length,
            data=frame.data,
            is_fd=frame.fd,
            bitrate_switch=frame.brs,
            error_state_indicator=frame.esi,
        )
        return message, self._filtered_there

    def _timestamp(self, device_time):
        """Seconds since the epoch: the dongle's clock, set by the arrival of the first frame."""
        if device_time is None:
            return time.time()
        if self._clock_offset is None:
            self._clock_offset = time.time() - device_time
        return device_time + self._clock_offset

    def send(self, msg, timeout=None):
        """Queues `msg`. With a `timeout` it also waits until another node acknowledged it, else raises
        `can.CanTimeoutError`; a message that was not acknowledged is dropped then."""
        if msg.is_error_frame:
            raise ValueError("an error frame can't be sent")
        frame = portwright.CanFrame(
            msg.arbitration_id,
            bytes(msg.data),
            extended=msg.is_extended_id,
            fd=msg.is_fd,
            brs=msg.bitrate_switch,
            remote=msg.is_remote_frame,
            length=msg.dlc if msg.is_remote_frame else 0,
        )
        with self._sending:
            try:
                if not timeout:
                    self._bus.send(frame)
                    return
                before = self._bus.flush(timeout=0)
                self._bus.send(frame, timeout=timeout)
                after = self._bus.flush(timeout=timeout)
                if after.waiting:
                    self._port.abort()
                    raise can.CanTimeoutError(f"no node acknowledged the message in {timeout} s")
            except portwright.Timeout as e:
                raise can.CanTimeoutError(str(e)) from e
            except (portwright.Error, ValueError) as e:
                raise can.CanOperationError(str(e)) from e
        if after.failed > before.failed:
            raise can.CanOperationError("a message was not acknowledged")

    def flush_tx_buffer(self):
        self._port.abort()

    @property
    def lost(self):
        """Received messages that never came here: a queue in the dongle was full."""
        return self._bus.lost

    @property
    def state(self):
        return _STATES.get(self._port.state.bus, can.BusState.ACTIVE)

    def shutdown(self):
        if self._is_shutdown:
            return
        super().shutdown()
        self._release()

    def _release(self):
        try:
            if self._bus is not None:
                self._bus.close()
                self._port.close()
        finally:
            if self._own_dongle is not None:
                self._own_dongle.close()

    @staticmethod
    def _detect_available_configs():
        return [
            {"interface": "portwright", "channel": channel, "device": info.serial}
            for info in portwright.list()
            for channel in CHANNELS
        ]


def _filter_texts(rule):
    """The filters of the dongle for one of python-can: a rule without `extended` takes both kinds of ID."""
    kinds = [bool(rule["extended"])] if "extended" in rule else [False, True]
    for extended in kinds:
        bits = _ID_BITS[extended]
        digits = 8 if extended else 3
        if rule["can_id"] & rule["can_mask"] & ~bits:
            # asks for a bit that these IDs don't have
            continue
        yield f"{rule['can_id'] & bits:0{digits}X}:{rule['can_mask'] & bits:X}"
