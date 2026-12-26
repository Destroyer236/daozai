//! 英菲克 2.4G 鼠标接收器的只读电量查询与型号识别。
//!
//! - `inphic-in10`（`1D57:FA65` 8K 接收器和 `1D57:FA60` IN6）：被动监听 5 字节 `0x03` 输入报告，帧格式和设备类型码
//!   参考 InphicBatteryTray（MIT），并由 Windows 11 实机抓包验证。
//!   https://github.com/Tan-TanZi/InphicBatteryTray
//! - `inphic-om6239`（`32C2:0027` OM6239 方案接收器，如 INX SE）：向 `0xFF0F` 集合发送
//!   `0x0E 0x20` 查询电量/在线状态，并通过 `0x0E 0x2D` 读取配对鼠标 FWID 区分已验证型号。
//!
//! 完整许可声明见 THIRD_PARTY_NOTICES.txt。

use super::super::usb_hid::{self, Handle};
use super::NativeRead;
use std::time::{Duration, Instant};

const REPORT_LEN: usize = 5;
const REPORT_ID: u8 = 0x03;
// 鼠标在线时约每 2 秒主动广播一次电量，3 秒窗口可稳定捕获一帧。
const PASSIVE_TIMEOUT: Duration = Duration::from_millis(3_000);

const OM6239_REPORT_ID: u8 = 0x0e;
const OM6239_CMD_DEVICE_INFO: u8 = 0x20;
const OM6239_CMD_MOUSE_ID: u8 = 0x2d;
const OM6239_OUTPUT_LEN: usize = 16;
const OM6239_INPUT_LEN: usize = 32;
const OM6239_TIMEOUT: Duration = Duration::from_millis(600);

pub(super) fn read_in10(instance: &str) -> Option<(u8, Option<bool>)> {
    let mut matches = usb_hid::collections(instance).into_iter().filter(|c| {
        (c.interface, c.usage_page, c.usage) == (Some(2), 0x000a, 0x0000)
            && c.input_len == REPORT_LEN
            && c.supports_report(REPORT_ID, false)
    });
    let collection = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let mut handle = collection.open_read_only()?;
    let fa60 = instance.strip_prefix("usb:").unwrap_or(instance).starts_with("USB\\VID_1D57&PID_FA60\\");
    let deadline = Instant::now() + PASSIVE_TIMEOUT;
    while Instant::now() < deadline {
        let reply = handle.read(deadline)?;
        if let Some(reading) = parse_passive(&reply, fa60) {
            return Some(reading);
        }
    }
    None
}

fn parse_passive(report: &[u8], fa60: bool) -> Option<(u8, Option<bool>)> {
    if report.len() != REPORT_LEN || (report[1] == 0x41) != fa60 {
        return None;
    }
    match report {
        [REPORT_ID, 0x41 | 0x73 | 0x90 | 0x93 | 0x95 | 0x98 | 0x99, 0x40 | 0x41, charge, level @ 0..=100] =>
        {
            let charging = match *charge {
                1 => Some(false),
                2 | 3 => Some(true),
                _ => None,
            };
            Some((*level, charging))
        }
        _ => None,
    }
}

pub(super) fn read_om6239(instance: &str) -> NativeRead {
    // 只在已核对的接收器上发出电量和型号查询。
    if !instance.strip_prefix("usb:").unwrap_or(instance).starts_with("USB\\VID_32C2&PID_0027\\") {
        return NativeRead::default();
    }
    let mut matches = usb_hid::collections(instance).into_iter().filter(|c| {
        (c.interface, c.usage_page, c.usage) == (Some(2), 0xff0f, 0x0001)
            && c.input_len == OM6239_INPUT_LEN
            && c.output_len == OM6239_OUTPUT_LEN
            && c.supports_report(OM6239_REPORT_ID, false)
            && c.supports_report(OM6239_REPORT_ID, true)
    });
    let Some(collection) = matches.next() else {
        return NativeRead::default();
    };
    if matches.next().is_some() {
        return NativeRead::default();
    }
    let Some(mut handle) = collection.open() else {
        return NativeRead::default();
    };
    let deadline = Instant::now() + OM6239_TIMEOUT;
    let battery = query_om6239(&mut handle, OM6239_CMD_DEVICE_INFO, deadline)
        .and_then(|reply| parse_om6239_device_info(&reply));
    let device_name = query_om6239(&mut handle, OM6239_CMD_MOUSE_ID, deadline)
        .and_then(|reply| parse_om6239_mouse_fwid(&reply))
        .and_then(om6239_mouse_name);
    NativeRead {
        battery,
        device_name,
        ..Default::default()
    }
}

fn query_om6239(handle: &mut Handle, cmd: u8, deadline: Instant) -> Option<Vec<u8>> {
    let mut request = [0u8; OM6239_OUTPUT_LEN];
    request[0] = OM6239_REPORT_ID;
    request[1] = cmd;
    if Instant::now() >= deadline || !handle.write(&request, deadline) {
        return None;
    }
    while Instant::now() < deadline {
        let reply = handle.read(deadline)?;
        if reply.len() >= 2 && reply[0] == OM6239_REPORT_ID && reply[1] == cmd {
            return Some(reply);
        }
    }
    None
}

fn parse_om6239_device_info(report: &[u8]) -> Option<(u8, Option<bool>)> {
    if report.len() < 10
        || report[0] != OM6239_REPORT_ID
        || report[1] != OM6239_CMD_DEVICE_INFO
    {
        return None;
    }
    // resp[8]: bit7 为充电标志，低 7 位为电量（0–100）；resp[9]: bit7 为鼠标在线标志。
    let online = report[9] & 0x80 != 0;
    let charging = report[8] & 0x80 != 0;
    let level = report[8] & 0x7f;
    if (!online && !charging) || level > 100 {
        return None;
    }
    Some((level, Some(charging)))
}

fn parse_om6239_mouse_fwid(report: &[u8]) -> Option<u32> {
    if report.len() < 12 || report[0] != OM6239_REPORT_ID || report[1] != OM6239_CMD_MOUSE_ID {
        return None;
    }
    let high = u16::from_le_bytes([report[8], report[9]]);
    let low = u16::from_le_bytes([report[10], report[11]]);
    let fwid = (u32::from(high) << 16) | u32::from(low);
    (fwid != 0).then_some(fwid)
}

fn om6239_mouse_name(fwid: u32) -> Option<&'static str> {
    match fwid {
        0x0071_0100 => Some("英菲克 INX SE"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inphic_in6_does_not_cross_match_shared_receivers() {
        let in6 = [3, 0x41, 0x40, 1, 100];
        assert_eq!(parse_passive(&in6, true), Some((100, Some(false))));
        assert_eq!(parse_passive(&in6, false), None);
        assert_eq!(parse_passive(&[3, 0x93, 0x40, 1, 74], true), None);
        assert_eq!(parse_passive(&[3, 0x41, 0x40, 3, 73], true), Some((73, Some(true))));
        assert_eq!(parse_passive(&[3, 0x41, 0x40, 1, 101], true), None);
        for code in [0x55, 0x10, 0x4e] {
            assert_eq!(parse_passive(&[3, code, 0x40, 1, 74], true), None);
        }
    }

    #[test]
    fn inphic_in10_parses_captured_reports_and_rejects_noise() {
        let parse_in10 = |report: &[u8]| parse_passive(report, false);
        // Windows 11 实测 1D57:FA65 抓包样本（50%，未充电）。
        assert_eq!(
            parse_in10(&[0x03, 0x93, 0x40, 0x01, 0x32]),
            Some((50, Some(false)))
        );
        // 充电与不同设备类型码。
        assert_eq!(
            parse_in10(&[0x03, 0x93, 0x41, 0x02, 0x64]),
            Some((100, Some(true)))
        );
        assert_eq!(
            parse_in10(&[0x03, 0x98, 0x40, 0x03, 0x50]),
            Some((80, Some(true)))
        );
        assert_eq!(parse_in10(&[0x03, 0x95, 0x40, 0x00, 0x00]), Some((0, None)));

        assert_eq!(parse_in10(&[0x04, 0x93, 0x40, 0x01, 0x32]), None);
        assert_eq!(parse_in10(&[0x03, 0x80, 0x40, 0x01, 0x32]), None);
        assert_eq!(parse_in10(&[0x03, 0x93, 0x20, 0x01, 0x32]), None);
        assert_eq!(parse_in10(&[0x03, 0x93, 0x40, 0x01, 0x65]), None);
        assert_eq!(parse_in10(&[0x03, 0x42, 0x40, 0x01, 0x32]), None);
        assert_eq!(parse_in10(&[0x03, 0x93, 0x40, 0x01]), None);
        assert_eq!(parse_in10(&[0x03, 0x93, 0x40, 0x01, 0x32, 0x00]), None);
    }

    #[test]
    fn inphic_om6239_parses_captured_device_info_and_rejects_sleep_or_noise() {
        // Windows 11 实测 32C2:0027（英菲克 INX SE）在线回包：50%、未充电。
        let awake = [
            0x0e, 0x20, 0x43, 0x15, 0x1b, 0x00, 0x10, 0x08, 0x32, 0xca, 0x00, 0x00,
        ];
        assert_eq!(parse_om6239_device_info(&awake), Some((50, Some(false))));

        // 实测休眠回包：resp[9] bit7 为 0，拒绝把缓存值当在线电量。
        let asleep = [
            0x0e, 0x20, 0x03, 0x15, 0x1b, 0x00, 0x10, 0x08, 0x32, 0x4a, 0x00, 0x00,
        ];
        assert_eq!(parse_om6239_device_info(&asleep), None);

        // 充电位为 1（含在线与休眠充电）。
        let mut charging = awake;
        charging[8] = 0x80 | 80;
        assert_eq!(parse_om6239_device_info(&charging), Some((80, Some(true))));
        charging[9] = 0x4a;
        assert_eq!(parse_om6239_device_info(&charging), Some((80, Some(true))));

        // 在线真实 0% 允许通过，超过 100 的越界值与无关/截断帧拒绝。
        let mut zero = awake;
        zero[8] = 0x00;
        assert_eq!(parse_om6239_device_info(&zero), Some((0, Some(false))));
        zero[8] = 101;
        assert_eq!(parse_om6239_device_info(&zero), None);
        assert_eq!(parse_om6239_device_info(&awake[..9]), None);
        let mut other_cmd = awake;
        other_cmd[1] = OM6239_CMD_MOUSE_ID;
        assert_eq!(parse_om6239_device_info(&other_cmd), None);
    }

    #[test]
    fn inphic_om6239_identifies_confirmed_mouse_fwid_and_ignores_unknown() {
        // Windows 11 实测 32C2:0027 CMD 0x2D 回包：FWID = 0x00710100（英菲克 INX SE）。
        let inx_se = [
            0x0e, 0x2d, 0x8d, 0xa4, 0x0f, 0xf7, 0xec, 0x00, 0x71, 0x00, 0x00, 0x01, 0x04, 0x02,
        ];
        assert_eq!(parse_om6239_mouse_fwid(&inx_se), Some(0x0071_0100));
        assert_eq!(om6239_mouse_name(0x0071_0100), Some("英菲克 INX SE"));
        assert_eq!(om6239_mouse_name(0x0071_0004), None);

        assert_eq!(parse_om6239_mouse_fwid(&inx_se[..11]), None);
        let mut zero = inx_se;
        zero[8..12].fill(0);
        assert_eq!(parse_om6239_mouse_fwid(&zero), None);
        let mut wrong_cmd = inx_se;
        wrong_cmd[1] = OM6239_CMD_DEVICE_INFO;
        assert_eq!(parse_om6239_mouse_fwid(&wrong_cmd), None);
    }
}
