"""雷蛇设备的已识别类型应独立于电量回包。"""

import sys
import unittest
from types import ModuleType
from unittest.mock import Mock, patch

from worker import Gateway, Receiver, ScopedDevice, ScopedProvider
from test_worker import FakeTransport

with patch.dict(sys.modules, {"hid": ModuleType("hid")}):
    from providers import razer


class RazerIdentityTests(unittest.TestCase):
    def poll(self, pid, reading=None):
        row = dict(product_id=pid, serial_number="receiver", path=b"fixture",
                   usage_page=0xFF14, usage=1)
        with patch.object(razer.hidlist, "enumerate", return_value=[row]), \
                patch.object(razer.RazerProvider, "_poll_group", return_value=reading), \
                patch.object(razer.RazerProvider, "_poll_v3", return_value=reading):
            return razer.RazerProvider().poll()

    def test_v3_retries_once_then_waits_for_a_push_and_dates_only_battery_reports(self):
        v3 = razer.blackshark_v3
        receiver = Receiver(0x1532, 0x0577, r"USB\VID_1532&PID_0577\RADIO")
        windows, device = Mock(), Mock()
        windows.paths_by_receiver.return_value = {receiver.identity: ("audio",)}
        windows.parent_for.return_value = receiver.identity
        windows.metadata.return_value = dict(path=b"audio", product_id=receiver.pid, usage_page=0xFF14, usage=1)
        transport = FakeTransport()
        transport.device = lambda: device
        gate = Gateway(transport, windows)
        gate.update([receiver])
        scoped = ScopedProvider(razer.RazerProvider, gate)
        device.write.return_value = 64
        device.read.return_value = []
        with patch.object(razer.hidlist, "enumerate", gate.enumerate), \
                patch.object(v3, "hid", Mock(device=lambda: ScopedDevice(gate))), \
                patch.object(v3.Session, "_listen"), patch.object(v3.time, "sleep"), \
                patch("time.monotonic", return_value=1000) as clock:
            self.assertIsNone(scoped.poll()[0].level)
            device.write.reset_mock()
            clock.return_value = 1010
            scoped.poll()
            device.write.assert_not_called()
            clock.return_value = 1061
            scoped.poll()
            self.assertTrue(device.write.called)
            device.write.reset_mock()
            clock.return_value = 1122
            scoped.poll()
            device.write.assert_not_called()
            battery = bytes.fromhex("02 02 60 00 00 00 05 00 00 80 21 01 01 61") + bytes(48) + b"\xa5\0"
            charging = bytes.fromhex("02 02 60 00 00 00 05 00 00 80 2a 01 01 00") + bytes(48) + b"\xcf\0"
            device.read.side_effect = [battery, [], charging, []]
            self.assertEqual(scoped.poll()[0].level, 97)
            clock.return_value = 1183
            cached, = scoped.poll()
            self.assertEqual((cached.level, cached.ui_params["daozai_observed"]), (97, 1122))
            device.write.assert_not_called()
            scoped.close()
            device.close.assert_called_once()

    def test_hyperpolling_only_confirms_mouse_on_battery_reply(self):
        mouse, = self.poll(0x00B3, (razer.STATUS_OK, 68, False))
        self.assertEqual((mouse.name, mouse.kind, mouse.level), ("Razer HyperPolling Dongle", "mouse", 68))

    def test_viper_reading_includes_mouse_type(self):
        mouse, = self.poll(0x00E6, (razer.STATUS_OK, 70, False))
        self.assertEqual((mouse.name, mouse.kind, mouse.level), ("Razer Viper V4 Pro", "mouse", 70))

    def test_identified_receivers_keep_their_type_without_battery(self):
        for pid, expected in [(0x00E6, "mouse"), (0x0577, "headset"), (0x025C, "keyboard")]:
            with self.subTest(pid=pid):
                identity, = self.poll(pid)
                self.assertEqual(identity.kind, expected)
                self.assertIsNone(identity.level)
                self.assertFalse(identity.charging_known)
                self.assertTrue(identity.ui_params["daozai_identity_confirmed"])
        self.assertEqual(self.poll(0x00B3), [])
