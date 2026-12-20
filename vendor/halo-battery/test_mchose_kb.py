"""用 #267 的 G98 V2 原始回包验证接收器采集入口。"""

import sys
import unittest
from types import ModuleType
from unittest.mock import Mock, patch

from worker import Engine, Gateway, Receiver, ScopedDevice, ScopedProvider
from test_worker import FakeTransport

with patch.dict(sys.modules, {"hid": ModuleType("hid")}):
    from provider_registry import PROVIDERS, MchoseKbProvider
    from providers import mchose_k99, mchose_kb


G98_V2_REPLY = bytes.fromhex("13 4A 01 00 02 39 00 00 00 00 00 00 00 00 00 00 00 00 00 99")
REQUEST = bytes.fromhex("13 4A 01") + bytes(16) + b"\x5e"


class MchoseKeyboardTests(unittest.TestCase):
    def test_k99_input_requests_a_sample_and_keeps_its_type_when_idle(self):
        receiver = Receiver(0x3837, 0x3033, r"USB\VID_3837&PID_3033\RADIO")
        windows = Mock()
        windows.paths_by_receiver.return_value = {receiver.identity: ("control", "keys")}
        windows.parent_for.return_value = receiver.identity
        windows.metadata.side_effect = lambda path, _: {
            "path": path.encode(), "vendor_id": receiver.vid, "product_id": receiver.pid,
            "product_string": "MCHOSE K99 V3 2.4G",
            "usage_page": 1, "usage": 0 if path == "control" else 6,
        }
        gate = Gateway(FakeTransport(), windows)
        gate.update([receiver])
        engine = Engine.__new__(Engine)
        engine.gate, engine.observed = gate, {}
        provider = mchose_k99.MchoseK99Provider
        scoped = ScopedProvider(provider, gate)
        scoped.wake = Mock()
        with patch.object(mchose_k99.hidlist, "enumerate", gate.enumerate), \
                patch.object(mchose_k99.KeyboardActivity, "start", return_value=True), \
                patch.object(provider, "_read", return_value=(57, True, 185)) as read:
            self.assertTrue(getattr(provider, "poll_on_activity", False))
            idle, = scoped.poll()
            identity, = engine.project([idle], {idle.key})
            self.assertEqual((identity["name"], identity["kind"], identity["level"], identity["fresh"]),
                             ("MCHOSE K99 V3", "keyboard", None, True))
            read.assert_not_called()

            activity = scoped.instances[receiver.identity][1].activity
            activity.observe(1, b"other-keyboard")
            scoped.wake.assert_not_called()
            activity.observe(1, b"keys")
            scoped.wake.assert_called_once_with()
            sampled, = scoped.poll()
            reading, = engine.project([sampled], {sampled.key})
            read.assert_called_once_with(b"control")
            self.assertEqual((reading["level"], reading["charging"], reading["fresh"]), (57, True, True))

            activity.last = None
            cached, = scoped.poll()
            self.assertEqual(cached.level, 57)
            read.assert_called_once()

    def test_k99_activity_survives_unavailable_key_metadata_and_preserves_sample_time(self):
        receiver = Receiver(0x3837, 0x3033, r"USB\VID_3837&PID_3033\RADIO")
        windows = Mock()
        windows.paths_by_receiver.return_value = {receiver.identity: ("control", "keys")}
        windows.metadata.side_effect = lambda path, _: None if path == "keys" else dict(
            path=b"control", product_id=receiver.pid, product_string="MCHOSE K99 V3", usage_page=1, usage=0)
        gate = Gateway(FakeTransport(), windows)
        gate.update([receiver])
        scoped = ScopedProvider(mchose_k99.MchoseK99Provider, gate)
        scoped.wake = Mock()
        with patch.object(mchose_k99.hidlist, "enumerate", gate.enumerate), \
                patch.object(mchose_k99.KeyboardActivity, "start", return_value=True), \
                patch.object(mchose_k99.MchoseK99Provider, "_read", side_effect=[None, (83, False, 83)]) as read, \
                patch("time.monotonic", return_value=1000) as clock:
            scoped.poll()
            activity = scoped.instances[receiver.identity][1].activity
            activity.observe(1, "unrelated")
            scoped.wake.assert_not_called()
            activity.observe(1, "keys")
            scoped.wake.assert_called_once()
            self.assertIsNone(scoped.poll()[0].level)
            clock.return_value = 1001
            activity.observe(1, "keys")
            scoped.poll()
            read.assert_called_once()
            clock.return_value = 1006
            activity.observe(1, "keys")
            self.assertEqual(scoped.wake.call_count, 2)
            self.assertEqual(scoped.poll()[0].level, 83)
            clock.return_value = 1246
            idle, = scoped.poll()
            self.assertEqual((idle.level, idle.ui_params["daozai_observed"]), (83, 1006))
            clock.return_value = 1907
            self.assertIsNone(scoped.poll()[0].level)
            self.assertEqual(read.call_count, 2)

    def test_k99_uses_ff31_when_generic_collection_rejects_write(self):
        row = dict(product_id=0x3033, product_string="MCHOSE K99 V3 2.4G")
        rows = [dict(row, usage_page=1, usage=0, path=b"generic"),
                dict(row, usage_page=0xFF31, usage=0x74, path=b"mi02"),
                dict(row, usage_page=0xFF70, usage=0x71, path=b"mi03")]
        reply = bytearray(64)
        reply[:5] = bytes.fromhex("aa 05 00 8b 38")
        reply[40] = 83
        generic, alt = Mock(), Mock()
        generic.write.return_value = -1
        alt.write.return_value = 65
        alt.read.side_effect = [bytes(64), bytes(reply)]
        provider = mchose_k99.MchoseK99Provider(Mock())
        with patch.object(mchose_k99.hidlist, "enumerate", return_value=rows), \
                patch.object(mchose_k99, "hid", Mock()) as hid:
            hid.device.side_effect = [generic, alt]
            result, = provider.poll()
            self.assertEqual((result.level, result.charging), (83, False))
            generic.open_path.assert_called_once_with(b"generic")
            alt.open_path.assert_called_once_with(b"mi02")
            alt.write.assert_called_once_with(bytes.fromhex("00 55 05 00 38 38") + bytes(59))
            reply[3] ^= 1
            self.assertIsNone(mchose_k99.parse_reply(reply))

    def test_shared_glw_receiver_names_an_idle_keyboard_from_its_own_descriptor(self):
        for product, expected in (("MCHOSE G75 V2 2.4G", "迈从 G75 V2"), ("MCHOSE K99 V3 2.4G", "MCHOSE K99 V3"),
                                  ("2.4G Receiver", "迈从 2.4G 键盘")):
            record = dict(product_id=0x3033, product_string=product, usage_page=1, usage=0, path=b"glw")
            activity = Mock()
            activity.active.return_value = False
            with patch.object(mchose_k99.hidlist, "enumerate", return_value=[record]), patch.object(mchose_k99, "hid", Mock()):
                status, = mchose_k99.MchoseK99Provider(activity).poll()
                self.assertEqual(status.name, expected)
                self.assertIsNone(status.level)
                mchose_k99.hid.device.assert_not_called()

    def poll(self, pid, rows, frame=G98_V2_REPLY):
        receiver = Receiver(0x41E4, pid, rf"USB\VID_41E4&PID_{pid:04X}\RADIO")
        device = Mock()
        device.write.return_value = len(REQUEST)
        device.read.return_value = list(frame)
        windows = Mock()
        windows.paths_by_receiver.return_value = {receiver.identity: tuple(rows)}
        windows.parent_for.return_value = receiver.identity
        windows.metadata.side_effect = lambda path, _: {
            "path": path.encode(), "vendor_id": receiver.vid, "product_id": pid,
            "product_string": "MCHOSE 2.4G Wireless", **rows[path],
        }
        transport = FakeTransport()
        transport.device = Mock(return_value=device)
        gate = Gateway(transport, windows)
        gate.update([receiver])
        self.assertIn(MchoseKbProvider, PROVIDERS)
        with patch.object(mchose_kb.hidlist, "enumerate", gate.enumerate), \
                patch.object(mchose_kb, "hid", Mock(device=lambda: ScopedDevice(gate))):
            statuses = ScopedProvider(MchoseKbProvider, gate).poll()
        engine = Engine.__new__(Engine)
        engine.gate, engine.observed = gate, {}
        return engine.project(statuses, {status.key for status in statuses}), device

    def test_g98_v2_reuses_shared_read_on_the_verified_collection(self):
        results, device = self.poll(0x2004, {
            "discovery": {"usage_page": 0xFF00, "usage": 2, "interface_number": 1},
            "control": {"usage_page": 0xFF02, "usage": 2, "interface_number": 2,
                        "mchose_g98_report_verified": True},
        })
        reading, = results
        self.assertEqual((reading["level"], reading["charging"], reading["online"]), (57, False, True))
        self.assertEqual((reading["vid"], reading["pid"], reading["kind"]), (0x41E4, 0x2004, "keyboard"))
        self.assertTrue(reading["fresh"])
        device.open_path.assert_called_once_with(b"control")
        device.write.assert_called_once_with(REQUEST)

    def test_g98_skips_unverified_collection_and_cable(self):
        entries = {"control": {"usage_page": 0xFF02, "usage": 2, "interface_number": 1}}
        results, device = self.poll(0x2004, entries)
        self.assertIsNone(results[0]["level"])
        device.write.assert_not_called()
        entries["control"]["mchose_g98_report_verified"] = True
        results, device = self.poll(0x2203, entries)
        self.assertEqual(results, [])
        device.write.assert_not_called()

    def test_g87_v2_can_share_the_2001_receiver_without_becoming_a_k87(self):
        for product, name in (("MCHOSE G87 V2 2.4G", "迈从 G87 V2"), ("2.4G Receiver", "迈从 2.4G 键盘")):
            results, _ = self.poll(0x2001, {"control": {
                "usage_page": 0xFF02, "usage": 2, "interface_number": 1, "product_string": product}})
            self.assertEqual(results[0]["name"], name)

    def test_k87_preserves_original_interface_and_charging_semantics(self):
        body = bytearray(G98_V2_REPLY[:-1])
        body[5:7] = bytes((50, 0x10))
        frame = bytes(body) + bytes((sum(body) & 0xFF,))
        results, device = self.poll(0x2001, {
            "control": {"usage_page": 0xFF02, "usage": 2, "interface_number": 1, "product_string": "MCHOSE K87"},
        }, frame)
        self.assertEqual((results[0]["name"], results[0]["level"], results[0]["charging"]),
                         ("MCHOSE K87", 50, True))
        device.write.assert_called_once_with(REQUEST)

    def test_rejects_bad_length_checksum_payload_length_and_level(self):
        bad_length = bytearray(G98_V2_REPLY[:-1])
        bad_length[4] = 1
        bad_level = bytearray(G98_V2_REPLY[:-1])
        bad_level[5] = 101
        for frame in (G98_V2_REPLY[:-1], G98_V2_REPLY[:-1] + b"\0",
                      bytes(bad_length) + bytes((sum(bad_length) & 0xFF,)),
                      bytes(bad_level) + bytes((sum(bad_level) & 0xFF,))):
            with self.subTest(frame=frame.hex()):
                self.assertIsNone(mchose_kb.parse_reply(frame))
