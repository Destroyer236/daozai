"""模拟共享键盘监听的启停，不调用系统输入或 HID 接口。"""
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch

from providers import atk_activity

K99 = "hid#vid_3837&pid_3033&mi_00#k99"
ATK = "hid#vid_373b&pid_111f&mi_00#atk"


class FakeWindow:
    def __init__(self, owner):
        self.owner = owner
        self.ready = Mock()
        self.stopped = Mock()
        self.stopped.is_set.return_value = False
        self.ok = True
        self.thread = Mock()

    def stop(self):
        self.stopped.is_set.return_value = True


class KeyboardInputTests(unittest.TestCase):
    def test_registration_and_activity_are_isolated_in_both_start_orders(self):
        for order in ((K99, ATK), (ATK, K99)):
            with self.subTest(order=order):
                broker = atk_activity._KeyboardInput()
                with patch.object(atk_activity, "_KEYBOARD_INPUT", broker), \
                        patch.object(atk_activity, "sys", SimpleNamespace(platform="win32")), \
                        patch.object(atk_activity, "_RawKeyboardWindow", wraps=FakeWindow) as factory:
                    first, second = atk_activity.KeyboardActivity(), atk_activity.KeyboardActivity()
                    for activity, path in zip((first, second), order):
                        activity.configure([path.encode()])
                        activity.wake = Mock()
                        self.assertTrue(activity.start())
                        self.assertTrue(activity.start())
                    factory.assert_called_once_with(broker)
                    window = broker.window
                    window.thread.start.assert_called_once_with()
                    broker.observe(window, 0, order[0])
                    broker.observe(window, 1, "")
                    broker.observe(window, 1, "other-keyboard")
                    first.wake.assert_not_called()
                    second.wake.assert_not_called()
                    broker.observe(window, 1, order[0].upper() + "#{GUID}")
                    first.wake.assert_called_once_with()
                    second.wake.assert_not_called()
                    self.assertTrue(first.active())
                    self.assertFalse(second.active())
                    first.close()
                    self.assertFalse(first.active())
                    self.assertFalse(window.stopped.is_set())
                    broker.observe(window, 1, order[0])
                    broker.observe(window, 1, order[1])
                    first.wake.assert_called_once_with()
                    second.wake.assert_called_once_with()
                    self.assertTrue(second.active())
                    second.close()
                    self.assertTrue(window.stopped.is_set())
                    broker.finished(window)
                    self.assertIsNone(broker.window)

    def test_replug_waits_for_old_window_cleanup_before_registering_again(self):
        broker = atk_activity._KeyboardInput()
        activity = atk_activity.KeyboardActivity()
        activity.wake = Mock()
        with patch.object(atk_activity, "_KEYBOARD_INPUT", broker), \
                patch.object(atk_activity, "sys", SimpleNamespace(platform="win32")), \
                patch.object(atk_activity, "_RawKeyboardWindow", wraps=FakeWindow) as factory:
            activity.configure([K99])
            self.assertTrue(activity.start())
            old = broker.window
            activity.close()
            self.assertTrue(old.stopped.is_set())
            activity.configure([K99])
            self.assertFalse(activity.start())
            broker.observe(old, 1, K99)
            activity.wake.assert_not_called()
            factory.assert_called_once_with(broker)
            broker.finished(old)
            self.assertEqual(factory.call_count, 2)
            self.assertIsNot(broker.window, old)
            self.assertTrue(activity.start())
            broker.observe(old, 1, K99)
            activity.wake.assert_not_called()
            broker.observe(broker.window, 1, K99)
            activity.wake.assert_called_once_with()
            activity.close()
