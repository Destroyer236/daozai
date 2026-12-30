"""兼容包状态查询的模拟报告和 Windows 接口校验。"""

import sys
from types import ModuleType, SimpleNamespace
import unittest
from unittest.mock import patch

from worker import Engine, Gateway, Receiver, ScopedProvider
from test_feedback_receivers import FakeDevice, report
import test_win_hid_mc_report as metadata
import test_sony_serial as serial
from receiver_status import CHANNELS, ReceiverStatusProvider, verified_channel

with patch.dict(sys.modules, {"hid": ModuleType("hid")}):
    from provider_registry import PROVIDERS, MchoseV7Provider
    from providers import compx, corsair, razer


def samples():
    # 各项均为 50%，只验证读到的字段，不把模拟值当实测值。
    yield 0x4001, [report("06 00 00 81 01 00 00 00 03 01 b2", 41)]
    yield 0x111F, [report("02 96 24 32 00", 32)]
    yield 0x5174, [report("02 15 32 00 51", 64)]
    yield 0x01DB, [report("04 72 00 1a 03 00 00 55 32 00", 64)]
    for pid in (0xD107, 0xD108):
        yield pid, [report("b4 06", 20) + report("b2", 44)]
    power = report("08 04 00 00 00 00 32 01", 16)
    yield 0xF575, [bytes.fromhex("08 03 00 00 00 01 01 99 3b fd 00 00 00 00 00 00 77"),
                   bytes.fromhex("08 04 00 00 00 02 32 00 0f 1c 00 00 00 00 00 00 ea")]
    for pid in (0xFB3E, 0xF58E, 0xD3FB):
        yield pid, [power + bytes([compx.checksum(power)])]
    for pid in (0x124F, 0x1155):
        yield pid, [report("08 72 00 00 00 07 01 32", 64)]
    for pid, model in ((0x5B5F, b"M057"), (0x5B2F, b"M800")):
        yield pid, [report("0c 01 20 00 01 01 10 00", 8) + model + bytes(6) + report("32 00 00 01", 15)]
    yield 0x1B84, [report("cc 12 07 00 00 00 32", 64), report("cc 12 08 00 00 01", 64)]
    yield 0x6013, [report("55 aa 01 00 03 00 01 0b 01 32", 64)]
    a5 = report("11 f9 fe ff 9d b8 ff ff ff ff ff cd ff", 21)
    yield 0x4762, [a5, a5]
    yield 0xFF30, [report("51 03 00 8a 24 12 ff 01", 21), report("51 06 01 00 8a 24 12 ff 00 00 00 32", 21)]
    yield 0x0703, [report("07 06 80 05 5d 07 00 cf 30", 62), report("07 05 00 00 01 32 00 01", 62)]
    yield 0x1870, [report("bb b0 00 00 00 01 32", 7)]
    for pid in (0xA860, 0x0048, 0x000C):
        yield pid, [report("00 a1 00 02 02 00 83 01 32", 65)]
    yield 0x226F, [report("04 aa 00 aa 00 00 00 00 ff", 64), report("04 1c 00 1a 02 00 00 00 32 01", 64)]
    yield 0xA272, [report("00 00 32 00 00 00 00 03", 65)]
    yield 0x0066, [report("b5 67 00 00 00 00 00 40", 8), report("b5 01 00 32", 8)]
    yield 0x2420, [report("00 aa 55", 65), report("00 01 32 00", 65)]


class ReceiverStatusTests(unittest.TestCase):
    def setUp(self):
        self.enterContext(patch("receiver_status.sleep"))
        self.enterContext(patch.dict(sys.modules, {"hid": SimpleNamespace(
            enumerate=lambda: self.rows, device=lambda: self.dev)}))

    def prepare(self, pid, replies, *, product=None, failed=False):
        (vid, _), channel = next(item for item in CHANNELS.items() if item[0][1] == pid)
        sizes = tuple(s[1] if s else 0 for s in channel.reports)
        if pid == 0x5174:
            sizes = (64, 64, 0)
        self.dev = FakeDevice(sizes, replies)
        dll = metadata.FakeHidMetadata(
            vid=vid, pid=pid, page=channel.usage[0] or 0xFF00, usage=channel.usage[1] or 0,
            input_length=sizes[0], output_length=sizes[1], feature_length=sizes[2],
            report_results={k: (0, 0) for k in range(3)} if failed else {})
        if product is None:
            product = channel.products[0] if channel.products else ""
        row = metadata.WinHidMcReportTest().metadata(
            dll, interface=2 if channel.interface is None else channel.interface, product=product)
        row["manufacturer_string"] = "Compx" if pid == 0xF575 else "Darmoshark"
        self.rows = [row]
        return ReceiverStatusProvider()

    def test_all_channels_require_descriptor_and_a_valid_response(self):
        self.assertIn(ReceiverStatusProvider, PROVIDERS)
        self.assertIn(MchoseV7Provider, PROVIDERS)
        self.assertCountEqual([pid for _, pid in CHANNELS], [pid for pid, _ in samples()])
        for pid, replies in samples():
            with self.subTest(pid=hex(pid)):
                provider = self.prepare(pid, replies)
                result, = provider.poll()
                self.assertEqual(result.level, 50)
                self.assertEqual(self.dev.closed, 1)
                if pid == 0x1870:
                    self.assertEqual(self.dev.open_read_only, [True])
                    self.assertFalse(self.dev.writes)
                self.assertEqual(provider.poll(), [])
                self.assertEqual(self.prepare(pid, [r[:3] for r in replies]).poll(), [])
                self.assertEqual(self.prepare(pid, replies, failed=True).poll(), [])
                self.assertFalse(self.dev.opened)

    def test_mercury_exact_report_and_negative_cases(self):
        online = bytes.fromhex("08 03 00 00 00 01 01 99 3b fd 00 00 00 00 00 00 77")
        power = bytes.fromhex("08 04 00 00 00 02 32 00 0f 1c 00 00 00 00 00 00 ea")
        status_request = bytes.fromhex("08 03 00 00 00 00 00 00 00 00 00 00 00 00 00 00 4a")
        power_request = bytes(compx.make_request())
        result, = self.prepare(0xF575, [status_request, online, power_request, power], product="2.4G Wireless Receiver").poll()
        self.assertEqual(result.level, 50)
        self.assertFalse(result.charging)
        self.assertTrue(result.charging_known)
        self.assertTrue(result.approx.startswith("about 50%"))
        self.assertEqual(self.dev.writes, [("output", status_request), ("output", power_request)])
        def mutate(frame, index, value):
            data = bytearray(frame)
            data[index] = value
            data[-1] = compx.checksum(data[:-1])
            return bytes(data)
        for usage, interface in [((0xFF04, 2), 1), ((0xFF03, 0), 1), ((0xFF05, 0), 1), ((0xFF02, 2), 0)]:
            self.assertFalse(verified_channel((0x3554, 0xF575), usage, interface, "2.4g wireless receiver",
                                              (17, 17, 0), lambda *_: True))
        self.assertFalse(self.prepare(0xF575, [mutate(online, 6, 0), power]).poll())
        self.assertEqual(self.dev.writes, [("output", status_request)])
        for replies in ([status_request], [online, power_request],
                        [online, mutate(power, 5, 1)], [online, mutate(power, 6, 101)],
                        [online, power[:-1] + bytes([power[-1] ^ 1])]):
            self.assertFalse(self.prepare(0xF575, replies).poll())
        state, = self.prepare(0xF575, [online, mutate(power, 7, 1)]).poll()
        self.assertTrue(state.charging)
        state, = self.prepare(0xF575, [online, mutate(power, 7, 2)]).poll()
        self.assertFalse(state.charging_known)
        provider = self.prepare(0xF575, [online, power], product="Other")
        self.assertFalse(provider.poll()); self.assertFalse(self.dev.opened)
        provider = self.prepare(0xF575, [online, power])
        self.rows[0]["manufacturer_string"] = "Other"
        self.assertFalse(provider.poll()); self.assertFalse(self.dev.opened)
        provider = self.prepare(0xF575, [online, power])
        self.rows *= 2
        self.assertFalse(provider.poll()); self.assertFalse(self.dev.opened)

    def test_aula_rejects_stale_offline_echo_and_invalid_levels(self):
        provider = self.prepare(0x4001, [])
        query = report("06 00 00 81 01 00 00 00 03", 41)
        self.assertEqual(provider.poll(), [])
        self.assertEqual(self.dev.writes, [("feature", query)])
        for seq, link, level in ((0, 1, 50), (1, 0, 50), (1, 1, 101), (1, 1, 0), (1, 0, 0)):
            r = bytearray(query)
            r[4], r[9], r[10] = seq, link, level
            self.assertFalse(self.prepare(0x4001, [r]).poll())
        self.assertFalse(self.prepare(0x4001, [], product="Other").poll())
        self.assertFalse(self.dev.opened)
        provider = self.prepare(0x4001, [])
        self.rows *= 2
        self.assertEqual(provider.poll(), [])
        self.assertFalse(self.dev.opened)

    def test_sc630_only_reports_a_new_reading_for_the_matching_parent(self):
        receivers = [Receiver(0xB6A4, 0x4001, rf"USB\VID_B6A4&PID_4001\{n}") for n in range(2)]
        self.prepare(0x4001, [])
        devices = {root.identity: FakeDevice((0, 0, 41), [
            report("06 00 00 81 01 00 00 00 03 01 b2", 41)]) for root in receivers}
        windows = SimpleNamespace(
            paths_by_receiver=lambda roots: {r.identity: (r.identity,) for r in roots},
            parent_for=lambda path: path,
            metadata=lambda path, root: dict(self.rows[0], path=path.encode(),
                                             serial_number="M100" if root == receivers[0] else "M210"))
        transport = SimpleNamespace(invoke=lambda action, _: action(),
                                    device=lambda: devices[gate.local.scope.root.identity])
        gate = Gateway(transport, windows)
        gate.install(sys.modules["hid"])
        gate.update(receivers)
        provider = ScopedProvider(ReceiverStatusProvider, gate)
        statuses = provider.poll()
        engine = Engine.__new__(Engine)
        engine.gate, engine.observed = gate, {}
        output = engine.project(statuses, {s.key for s in statuses})
        self.assertEqual([(s["usb_instance"], s["level"], s["charging"]) for s in output],
                         [(receivers[0].instance, 50, True)])
        self.assertFalse(devices[receivers[1].identity].opened)
        self.assertFalse(provider.poll())

    def test_placeholder_and_inactive_receivers(self):
        result, = self.prepare(0x111F, [report("02 96 24 64 01", 32)]).poll()
        self.assertTrue(result.charging)
        self.assertIsNone(result.level)
        self.assertFalse(self.prepare(0x5174, [report("02 15 32 00 60", 64)]).poll())
        self.assertFalse(self.prepare(0x0066, [report("b5 67 00 00 00 00 00 40", 8)]).poll())
        self.assertFalse(self.prepare(0x2420, [report("00 01 32", 65)]).poll())
        self.assertEqual(len(self.dev.writes), 1)
        self.assertFalse(self.prepare(0x2420, [report("00 aa 55", 65), report("00 01 32 01", 65)]).poll())

    def test_shared_receiver_and_charging(self):
        self.assertFalse(self.prepare(0x226F, [report("04 aa 00 aa", 64)]).poll())
        self.assertEqual(len(self.dev.writes), 1)
        self.assertFalse(self.prepare(0x000C, [], product="Other").poll())
        self.assertFalse(self.dev.opened)
        state, = self.prepare(0x5174, [report("02 15 32 00 52", 64)]).poll()
        self.assertTrue(state.charging)
        state, = self.prepare(0x6013, [report("55 aa 01 00 03 00 01 0b 01 b2", 64)]).poll()
        self.assertTrue(state.charging)
        self.assertTrue(state.charging_known)

    def test_existing_receivers_remain_registered(self):
        self.assertIn(corsair.CorsairProvider, PROVIDERS)
        self.assertIn(razer.RazerProvider, PROVIDERS)
        self.assertIn(0x0A55, corsair.VOID_PIDS)
        self.assertIn(0x00B0, razer.KNOWN)
        self.assertIn(0x0271, razer.KNOWN)

    def test_n9_checks_parent_interface_and_link_before_battery(self):
        from sony_serial import AtkN9SerialProvider

        root = Receiver(0x373B, 0x1204, r"USB\VID_373B&PID_1204\FIRST")
        for state in (0, 1):
            status = report("04 00 04 00", 4) + bytes([state]) + bytes(59)
            port = serial.FakePort(serial.FakeClock(), report("04 00 82", 64), status[:3], status[3:],
                                   report("04 00 03 00 b2", 64))
            windows = serial.FakeWindows({"Path-A": port})
            windows.nodes[2] = root.instance, None
            provider = AtkN9SerialProvider(root, windows=windows)
            self.assertEqual(provider.poll(), [])
            self.assertFalse(windows.opened)
            windows.nodes[1] = r"USB\VID_373B&PID_1204&MI_05\IFACE_A", 2
            readings = provider.poll()
            self.assertEqual([(r.level, r.charging_known) for r in readings], [(50, False)] if state else [])
            self.assertEqual(port.commands, [report("02 00 04", 64), report("02 00 03", 64)][:1+state])
            self.assertEqual(windows.baud, 9600)
            self.assertTrue(port.closed)

    def test_scorpio_uses_only_its_control_interface(self):
        from misiom import ScorpioProvider, read_level
        from unittest.mock import Mock

        root = Receiver(0x3206, 0x7015, r"USB\VID_3206&PID_7015\FIRST")
        interface = r"USB\VID_3206&PID_7015&MI_00\FIRST"
        cfg = Mock()
        cfg.children.return_value = [(3, interface)]
        path = r"\\?\usb#vid_3206&pid_7015&mi_00#first#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\xmosctl"
        cfg.paths.return_value = {path}
        self.rows = [{"product_string": "MISIOM-Scorpio"}]
        sys.modules["hid"].enumerate = lambda *_: self.rows
        provider = ScorpioProvider(root)
        with patch("misiom._CfgMgr", return_value=cfg), patch("misiom.read_level", return_value=50) as read:
            sample, = provider.poll()
            self.assertEqual((sample.level, sample.charging_known), (50, False))
            read.assert_called_once_with(path)
            cfg.children.assert_called_once_with(root.instance)
            cfg.paths.return_value = {path.replace("first", "other")}
            self.assertFalse(provider.poll())
            self.rows = [{"product_string": "Unknown"}]
            cfg.paths.return_value = {path}
            self.assertFalse(provider.poll())
            self.assertEqual(read.call_count, 1)

        api = Mock()
        api.CreateFileW.return_value = 4

        def ioctl(handle, code, request, size, output, length, *args):
            self.assertEqual((handle, code, size, length), (4, 0x2214D3, 128, 128))
            self.assertEqual(bytes(request), report("17 00 00 00 43 00 00 00 17 00 00 00 87 00 00 00 00 00 00 00 00 00 00 00 01", 128))
            output[0:2] = reply
            return True

        api.DeviceIoControl.side_effect = ioctl
        for reply, expected in ((b"\x87\x32", 50), (b"\x87\0", None), (b"\0\0", None),
                                (b"\x87\x65", None), (b"\x88\x32", None)):
            self.assertEqual(read_level(path, api), expected)
        self.assertEqual(api.CloseHandle.call_count, 5)
