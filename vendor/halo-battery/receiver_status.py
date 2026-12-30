"""无线兼容包中已查明状态报告的接收器。查询只针对当前 USB 父设备下的唯一控制集合。"""

from dataclasses import dataclass
from time import sleep
from typing import Callable

from providers.base import DeviceStatus, Provider


def _feature(dev, request, wait=0.08, attempts=1):
    if dev.send_feature_report(request) != len(request):
        return
    for _ in range(attempts):
        sleep(wait)
        r = bytes(dev.get_feature_report(request[0], len(request)))
        if len(r) == len(request) and r[0] == request[0] and r != request:
            yield r


def _ask(dev, request, decode, **kwargs):
    from feedback_receivers import _read_interrupt_battery
    return _read_interrupt_battery(dev, request, decode, **kwargs)


def _sc630(dev, seq):
    # AULA-SC630Pro Gaming Mouse 1.0.4，Ndevice.json 中 4001 对应无线 M100。
    # 查询 81 只读三个状态字节。序号用于拒绝休眠前留在接收器里的旧响应。
    req = bytes((6, 0, 0, 0x81, seq, 0, 0, 0, 3)).ljust(41, b"\0")
    for r in _feature(dev, req, 0.10, 3):
        if r[3:9] == req[3:9] and r[9] in (1, 2) and 1 <= (r[10] & 127) <= 100:
            return r[10] & 127, bool(r[10] & 128)


def _a87(dev, _):
    # ATK HUB 3.2.37，HFD getPowerInfo。充电时固件可能返回占位电量。
    def decode(r):
        if len(r) == 32 and r[:3] == b"\x02\x96\x24":
            if r[4] == 1:
                return None, True
            if r[4] == 0 and 1 <= r[3] <= 100:
                return r[3], False

    return _ask(dev, b"\0\x02\x96\x24".ljust(33, b"\0"), decode, timeout=0.8)


def _kp70(dev, _):
    # 北通鲲鹏 70C 使用明文状态命令。参考 myfinder-device-battery/engine/providers/betop.py。
    caps = dev.get_report_lengths()

    def decode(r):
        if (len(r) == caps["input"] and r[:2] == b"\x02\x15" and 1 <= r[2] <= 100
                and r[3] == 0 and r[4] & 0xF0 == 0x50):
            return r[2], bool(r[4] & 15)

    return _ask(dev, b"\x02\x15".ljust(caps["output"], b"\0"), decode, input_length=caps["input"])


def _mx83(dev, _):
    # 与 MX 3.0S 共用 FF1C 状态查询。只接受状态回复，排除原样回显。
    from providers import cherry
    request = cherry.build_query()

    def decode(r):
        if len(r) == 64 and r != request and r[:8] == request[:8] and r[9] in (0, 1):
            return cherry.parse_reply(r)

    return _ask(dev, request, decode)


def _jz_m5(dev, _):
    # https://github.com/V-Conet/wukong-driver/blob/main/docs/PROTOCOL.md
    def decode(r):
        if len(r) == 64 and r[:2] == b"\xb4\x06" and 1 <= (r[20] & 127) <= 100:
            return r[20] & 127, bool(r[20] & 128)

    return _ask(dev, b"\xb3\x06".ljust(64, b"\0"), decode)


def _compx(dev, _):
    from feedback_receivers import _decode_compx_power
    from providers import compx
    return _ask(dev, bytes(compx.make_request()), _decode_compx_power)


def _mercury(dev, _):
    # #267 的 Mercury M2 实机回包（7975985291）：3554:F575，MI01 FF02:0002。
    # 先确认在线，再查电量。排除请求回显和其他类型的回包，保留接收器返回的近似百分比。
    from feedback_receivers import _decode_ipi_qi_pro_online, _decode_compx_power
    from providers import compx
    online = bytes((8, 3)) + bytes(14)
    online += bytes((compx.checksum(online),))
    if _ask(dev, online, _decode_ipi_qi_pro_online) is not True:
        return None
    request = bytes(compx.make_request())

    def decode(reply):
        if len(reply) != 17 or reply[:6] != bytes((8, 4, 0, 0, 0, 2)):
            return None
        return _decode_compx_power(reply)

    return _ask(dev, request, decode)


def _bitmouse(dev, _):
    # ATK Zero 和 NK 的电量命令相同，充电命令不同，此处只取百分比。
    from providers import atk_bitmouse

    def decode(r):
        if len(r) == 64 and r[:3] == b"\x08\x72\x00" and r[5:7] == b"\x07\x01" and 1 <= r[7] <= 100:
            return r[7], None

    return _ask(dev, bytes(atk_bitmouse.make_request(7)), decode)


def _sc580_or_m800(dev, seq):
    # 接收器共享 0C/20 只读信息页，以回包里的型号、序号和链路状态区分。
    request = bytes((12, 1, 32, 0, seq)).ljust(33, b"\0")
    for r in _feature(dev, request, 0.05, 3):
        if r[:8] != request[:5] + b"\x01\x10\x00" or r[18] > 100 or r[19] > 2:
            continue
        yield r


def _sc580(dev, seq):
    for r in _sc580_or_m800(dev, seq):
        if r[8:12] not in (b"M057", b"M137") or r[21] != 1:
            continue
        if r[19] == 2 and r[18] != 100:
            continue
        return (None if r[19] == 1 and r[18] == 100 else r[18]), r[19] == 1


def _m800(dev, seq):
    for r in _sc580_or_m800(dev, seq):
        if r[8:12] in (b"M800", b"M802") and (r[18] or r[19]):
            if r[19] == 1:
                return None, True
            if not r[19] or r[18] == 100:
                return r[18], False


def _pelta(dev, _):
    # G-Helper 的 Pelta 电量命令。命令 08 单独取充电状态，未响应时保留真实百分比。
    def query(command, index, maximum):
        request = bytes((0xCC, 0x12, command)).ljust(64, b"\0")

        def decode(r):
            if (len(r) == 64 and r[:3] == request[:3] and r != request
                    and r[5:7] != b"\xff\xaa" and r[index] <= maximum):
                return r[index]

        return _ask(dev, request, decode)

    level = query(7, 6, 100)
    if level is not None:
        state = query(8, 5, 1)
        return level, None if state is None else bool(state)


def _r9(dev, _):
    from mchose_feedback import V9_QUERY

    def decode(r):
        if (len(r) != 64 or r[:3] != b"\x55\xaa\x01" or r[3] not in (0, 1)
                or not 3 <= r[4] <= 56 or r[5:8] not in (b"\0\x01\x0b", b"\0\x04\x22")):
            return
        checksum = 0
        if r[3]:
            for value in r[3:7+r[4]]:
                checksum ^= value
        if r[7+r[4]] == checksum and r[8] and (r[9] & 127) <= 100:
            return r[9] & 127, bool(r[9] & 128)

    return _ask(dev, V9_QUERY, decode)


def _a5_g3(dev, _):
    # 0BDA 也用于非鼠标设备。要求产品名、回报的 PID 和连续两次状态均一致。
    size = dev.get_report_lengths()["feature"]
    req = (b"\x11\xf9" + b"\xff" * 19).ljust(size, b"\0")
    previous = None
    for _ in range(3):
        r = next(_feature(dev, req, 0.09), None)
        if not r or r[:2] != req[:2]:
            previous = None
            continue
        data = bytes(x ^ 255 for x in r[2:13])
        if data[:2] not in (b"\x01\x00", b"\xda\x0b") or data[2:4] != b"\x62\x47" or data[9] > 100:
            return
        if data == previous:
            return data[9], None
        previous = data


def _m3(dev, _):
    # Darmoshark M3，先确认已连接 FF12，再读 06 信息页，防止上次的缓存被误认作新数据。
    identity = b"\x8a\x24\x12\xff"
    for command in (3, 6):
        req = bytes((0x51, command)).ljust(21, b"\0")
        r = next((r for r in _feature(dev, req, 0.05, 4) if r[:2] == req[:2]), None)
        if not r or (command == 3 and (r[3:7] != identity or not r[7])):
            return
    if r[2] == 1 and r[4:8] == identity and r[11] <= 100:
        return r[11], None


def _infinity97(dev, _):
    # AM Master 的 RACE 30CF。先拼完整帧，丢弃应答确认、其他通道和离线鼠标。
    pending = bytearray()

    def decode(r):
        if len(r) != 62 or r[0] != 7 or r[2] not in (0, 128) or not 1 <= r[1] <= 59:
            pending.clear()
            return
        pending.extend(r[3:3+r[1]])
        while len(pending) >= 4:
            size = 4 + int.from_bytes(pending[2:4], "little")
            if pending[0] not in (5, 21) or pending[1] not in (91, 93) or not 6 <= size <= 256:
                del pending[0]
                continue
            if len(pending) < size:
                break
            frame = pending[:size]
            del pending[:size]
            if (size >= 11 and frame[4:6] == b"\xcf\x30" and frame[10]
                    and frame[7] in (0, 1) and frame[8] <= 100):
                return frame[8], bool(frame[7])

    request = bytes.fromhex("06 06 80 05 5A 02 00 CF 30").ljust(62, b"\0")
    return _ask(dev, request, decode, max_reports=16, timeout=0.8)


def _mt760(dev, _):
    # 被动接收 BB B0，不发送指令。鼠标休眠时不会产生新帧。
    size = dev.get_report_lengths()["input"]
    for _ in range(6):
        r = bytes(dev.read(size, 60))
        if len(r) == size and r[:2] == b"\xbb\xb0" and r[5] == 1 and r[6] <= 100:
            return r[6], None


def _feature83(dev, _):
    # WLmouse 与 LAMZU Aurora 的 83 状态查询。A0、A2、A3 和未连接占位均不刷新电量。
    req = bytes.fromhex("00 00 00 02 02 00 83").ljust(65, b"\0")
    if dev.send_feature_report(req) != len(req):
        return
    for _ in range(5):
        sleep(0.05)
        r = bytes(dev.get_feature_report(0, 65)).removeprefix(b"\0")
        if (len(r) == 64 and r[0] == 0xA1 and r[2:6] == b"\x02\x02\0\x83"
                and r[6] in (0, 1) and 1 <= r[7] <= 100):
            return r[7], bool(r[6])


def _machenike(dev, _):
    # 226F 共用编号。按 L7 Air 1K 驱动先查在线标志，仅在接收器明确应答后查询电量。
    def online(r):
        if len(r) == 64 and r[0] == 4 and r[3] == 0xAA and r[7] == 0:
            return r[8] == 0xFF

    if not _ask(dev, bytes.fromhex("04 aa 00 aa").ljust(64, b"\0"), online, timeout=0.8):
        return
    request = bytes.fromhex("04 1c 00 1a 02").ljust(64, b"\0")

    def decode(r):
        if (len(r) == 64 and r != request and r[0] == 4 and r[3] == 0x1A
                and r[7] == 0 and r[8] <= 100 and r[9] in (0, 1, 2)):
            return r[8], True if r[9] == 1 else None

    return _ask(dev, request, decode, timeout=0.8)


def _raigor(dev, _):
    # 只有 B5 01 是电量。B5 67 的 40 是已连接标志。
    def decode(r):
        if len(r) == 8 and r[:2] == b"\xb5\x01" and 1 <= (r[3] & 127) <= 100:
            return r[3] & 127, None

    return _ask(dev, b"\xb5\x01".ljust(8, b"\0"), decode, max_reports=16, timeout=1.5)


def _yzw(dev, _):
    # DeviceYZW 先确认无线模式，再读在线状态和百分比。只操作 Feature 报告。
    mode = b"\0\xfd".ljust(65, b"\0")
    if not any(r[1:3] == b"\xaa\x55" for r in _feature(dev, mode, attempts=3)):
        return
    for r in _feature(dev, b"\0\xfb".ljust(65, b"\0"), attempts=3):
        if r[1] == 1:
            if r[3] == 0 and 1 <= r[2] <= 100:
                return r[2], None
            return


def _vk87(dev, _):
    # FerrisPulse ValkyrieDeviceHelper 的 87 MAX V2 回包。
    for r in _feature(dev, b"\0\xf7".ljust(65, b"\0"), 0.02, 2):
        if r[:2] == b"\0\0" and 1 <= r[2] <= 100 and r[4] == 0 and r[7] in (1, 3):
            return r[2], None


@dataclass(frozen=True)
class Channel:
    label: str
    kind: str
    usage: tuple
    # 按输入、输出、特性排列。每项为报告编号和允许的完整长度。
    reports: tuple
    read: Callable
    interface: int | None = None
    products: tuple = ()

    def accepts(self, usage, interface, product):
        return (all(v is None or v == n for v, n in zip(self.usage, usage))
                and (self.interface is None or interface == self.interface)
                and (not self.products or product in self.products))

    def lengths_ok(self, lengths):
        return all(spec is None or size in spec[1:] for spec, size in zip(self.reports, lengths))


def _io(report, size, output=None):
    return ((report, size), (report if output is None else output, size), None)


def _feature_only(report, *sizes):
    return (None, None, (report, *sizes))


# 仅登记有明确状态指令的接口，产品串来自各自驱动；共用编号保留通用名称。
CHANNELS = {
    (0x1EA7, 0x0066): Channel("2.4G 无线鼠标", "mouse", (0xFFB5, 1), _io(0xB5, 8), _raigor),
    (0x25A7, 0x2420): Channel("2.4G 无线键盘", "keyboard", (1, 6), _feature_only(0, 65), _yzw, interface=0),
    (0xB6A4, 0x4001): Channel("狼蛛 SC630 Pro", "mouse", (0xFF01, 1), _feature_only(6, 41),
                             _sc630, products=("2.4g gaming mouse", "aula-sc630pro", "aula sc630pro", "aula sc630 pro")),
    (0x373B, 0x111F): Channel("ATK A87 Pro", "keyboard", (0xFF60, 0x61), _io(0, 33), _a87),
    (0x046A, 0x01DB): Channel("CHERRY MX 8.3", "keyboard", (0xFF1C, 0x92), _io(4, 64), _mx83),
    (0x362D, 0xD107): Channel("京东京造 M5", "mouse", (0xFFC1, 1), _io(0xB4, 64, 0xB3), _jz_m5),
    (0x362D, 0xD108): Channel("京东京造 M5", "mouse", (0xFFC1, 1), _io(0xB4, 64, 0xB3), _jz_m5),
    (0x3554, 0xF575): Channel("GravaStar Mercury 系列", "mouse", (0xFF02, 2), _io(8, 17), _mercury,
                             interface=1, products=("2.4g wireless receiver",)),
    (0x3554, 0xFB3E): Channel("VGN 无线鼠标", "mouse", (0xFF02, 2), _io(8, 17), _compx),
    (0x3554, 0xF58E): Channel("ATK/VXE 1K", "mouse", (0xFF02, 2), _io(8, 17), _compx),
    (0x35BB, 0xD3FB): Channel("HECATE 无线鼠标", "mouse", (0xFF02, 2), _io(8, 17), _compx),
    (0x373B, 0x124F): Channel("ATK L0 8K", "mouse", (0xFF05, 1), _io(8, 64), _bitmouse),
    (0x373B, 0x1155): Channel("ATK GEM 8K", "mouse", (0xFF05, 1), _io(8, 64), _bitmouse),
    (0x248D, 0x5B5F): Channel("狼蛛 SC580 系列", "mouse", (0xFF00, 1), _feature_only(12, 33), _sc580),
    (0x248A, 0x5B2F): Channel("多彩 M800 系列", "mouse", (0xFF00, 1), _feature_only(12, 33), _m800),
    (0x0B05, 0x1B84): Channel("ROG Pelta", "headset", (0xFF00, None), _io(0xCC, 64), _pelta),
    (0x3837, 0x6013): Channel("迈从 R9", "headset", (0xFF07, 0x222), _io(0x55, 64), _r9,
                             products=("mchose r9", "bestechnic mchose r9")),
    (0x0BDA, 0x4762): Channel("迈从无线鼠标", "mouse", (0xFF01, 1), _feature_only(17, 21, 65), _a5_g3,
                             products=("a5 ultra", "mchose a5 ultra", "g3 mouse 8k", "g3 mouse 4k",
                                       "mchose g3 ultra 8k", "mchose g3 ultra 4k")),
    (0x248A, 0xFF30): Channel("达摩鲨 M3", "mouse", (0x8C, 1), ((0x54, 33), None, (0x51, 21)), _m3,
                             interface=1, products=("rf dongle",)),
    (0x0E8D, 0x0703): Channel("怒喵 AM Infinity .97", "mouse", (0xFF13, 1), _io(7, 62, 6), _infinity97,
                             products=("am infinity .97",)),
    (0x24AE, 0x1870): Channel("雷柏 MT760L", "mouse", (0xFF00, 2), ((0xBB, *range(7, 65)), None, None), _mt760),
    (0x36A7, 0xA860): Channel("WLmouse Beast G", "mouse", (0xFFFF, 0), _feature_only(0, 65), _feature83),
    (0x320F, 0x226F): Channel("机械师无线鼠标", "mouse", (0xFF1C, 0x92), _io(4, 64), _machenike,
                             products=("2.4g wireless receiver", "machenike l7 air 1k")),
    # 仅用 Aurora 83 通道。旧版 lamzu_sw 及其试探命令保持停用。
    (0x37B0, 0x000C): Channel("LAMZU Tachi", "mouse", (0xFFFF, 0), _feature_only(0, 65), _feature83,
                             interface=2, products=("lamzu tachi 8k receiver",)),
    (0x37B0, 0x0048): Channel("LAMZU Orbital 8K", "mouse", (0xFFFF, 0), _feature_only(0, 65), _feature83, interface=2),
    (0x374A, 0xA272): Channel("VK 87 MAX V2", "keyboard", (None, None), _feature_only(0, 65), _vk87),
    (0x20BC, 0x5174): Channel("北通鲲鹏 70C", "gamepad", (None, 3), ((2, *range(5, 65)), (2, *range(5, 65)), None), _kp70),
}


def verified_channel(identity, usage, interface, product, lengths, verify):
    channel = CHANNELS.get(identity)
    if not channel or not channel.accepts(usage, interface, product):
        return False
    if channel.read is _kp70 and usage[0] not in (0x00FF, 0xFF00):
        return False
    if channel.read is _vk87 and usage[0] < 0xFF00:
        return False
    return channel.lengths_ok(lengths) and all(
        verify(kind, spec[0], lengths[kind]) for kind, spec in enumerate(channel.reports) if spec)


class ReceiverStatusProvider(Provider):
    name = "receiver_status"

    def __init__(self):
        self.sequence = 0

    def poll(self):
        import hid

        # worker 已按物理父设备隔离，每次仅枚举当前实例的路径。
        candidates = [row for row in hid.enumerate() if row.get("status_channel_verified") is True]
        if len(candidates) != 1:
            return []
        row = candidates[0]
        vid, pid = row["vendor_id"], row["product_id"]
        channel = CHANNELS.get((vid, pid))
        if not channel:
            return []
        if channel.read is _m3 and (row.get("manufacturer_string") or "").strip().casefold() != "darmoshark":
            return []
        if channel.read is _mercury and (row.get("manufacturer_string") or "").strip().casefold() != "compx":
            return []
        if channel.read is _sc630:
            model = (row.get("serial_number") or "").strip().upper()
            if model.startswith("M") and model[1:4].isdigit() and model[:4] != "M100":
                return []
        device = hid.device()
        try:
            device.open_path(row["path"], read_only=channel.read is _mt760)
            lengths = device.get_report_lengths()
            if not channel.lengths_ok((lengths["input"], lengths["output"], lengths["feature"])):
                return []
            self.sequence = self.sequence % 255 + 1
            sample = channel.read(device, self.sequence)
        except (OSError, ValueError):
            return []
        finally:
            device.close()
        if sample is None:
            return []
        level, charging = sample
        return [DeviceStatus(f"{vid:04x}:{pid:04x}", channel.label, level, charging is True,
                             source=self.name, kind=channel.kind, charging_known=charging is not None,
                             approx=f"about {level}% (receiver grade)" if channel.read is _mercury and level is not None else "")]
