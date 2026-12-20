"""Misiom O HUB 1.1.1 的 Scorpio 电量查询。仅使用已安装的厂商控制接口。"""

import ctypes
import struct
from uuid import UUID

from dji_winusb import _CfgMgr
from halo.native_io import WindowsApi
from providers.base import DeviceStatus
from win_hid import USB_INSTANCE


CONTROLS = (
    (UUID("6994ad04-93ef-11d0-a3cc-00a0c9223196"), "xmosctl"),
    (UUID("50894fa4-9206-4a91-8728-cf6f268f271d"), "control"),
)


def read_level(path, api=None):
    # 复用已声明的内核函数签名。控制驱动同步填充固定大小缓冲区，返回长度可能为零。
    if api is None:
        api = WindowsApi()._dll
    handle = api.CreateFileW(path, 0xC0000000, 3, None, 3, 0, None)
    if not handle or handle == ctypes.c_void_p(-1).value:
        return
    try:
        request = ctypes.create_string_buffer(128)
        struct.pack_into("<7I", request, 0, 0x17, 0x43, 0x17, 0x87, 0, 0, 1)
        reply = ctypes.create_string_buffer(128)
        count = ctypes.c_ulong()
        if api.DeviceIoControl(handle, 0x2214D3, request, 128, reply, 128, ctypes.byref(count), None):
            code, level = reply.raw[:2]
            if code == 0x87 and 1 <= level <= 100:
                return level
    finally:
        api.CloseHandle(handle)


class ScorpioProvider:
    name = "misiom_scorpio"
    target = (0x3206, 0x7015)

    def __init__(self, receiver):
        self.receiver = receiver

    def poll(self):
        import hid

        instance = self.receiver.instance
        match = USB_INSTANCE.fullmatch(instance)
        if ((self.receiver.vid, self.receiver.pid) != self.target or not match
                or tuple(int(v, 16) for v in match.groups()) != self.target):
            return []
        if not any((r.get("product_string") or "").strip().casefold() == "misiom-scorpio"
                   for r in hid.enumerate(*self.target)):
            return []
        try:
            cfg = _CfgMgr()
            children = [child for _, child in cfg.children(instance)
                        if child.casefold().startswith("usb\\vid_3206&pid_7015&mi_00\\")]
            if len(children) != 1:
                return []
            child, = children
            prefix = "\\\\?\\" + child.casefold().replace("\\", "#")
            for guid, ref in CONTROLS:
                expected = f"{prefix}#{{{guid}}}\\{ref}"
                paths = [p for p in cfg.paths(child, guid) if p.casefold() == expected]
                if len(paths) == 1:
                    level = read_level(paths[0])
                    if level is not None:
                        return [DeviceStatus("3206:7015", "Misiom Scorpio", level, False,
                                             source=self.name, kind="headset", charging_known=False)]
                    break
        except OSError:
            return []
        return []
