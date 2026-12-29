//! 2.4G 接收器的只读电量查询。
//!
//! CompX 帧格式和回包样本参考 HaloBattery（MIT）与 python-pulsar-mouse-tool（MIT）。
//! https://github.com/HeyOkay/HaloBattery/blob/15a73ac4d88435a771b0060b28171733a43dab06/providers/compx.py
//! https://github.com/andrewrabert/python-pulsar-mouse-tool
//!
//! 完整许可声明见 THIRD_PARTY_NOTICES.txt。

mod aw610m;
mod compx_keyboard;
mod feature_mice;
mod hyperx;
mod inphic;
mod mchose;
mod steelseries;
mod xm2we;

use super::compat::BatteryProtocol;
use super::usb_hid::{self, Handle};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

const COMPX_REPORT_LEN: usize = 17;
const COMPX_QUERY: [u8; 2] = [0x08, 0x04];
const HIDPP_REPORT_LEN: usize = 20;
const HIDPP_LONG_REPORT: u8 = 0x11;
const HIDPP_UNIFIED_BATTERY: [u8; 2] = [0x10, 0x04];
const HIDPP_REQUEST_TIMEOUT: Duration = Duration::from_millis(140);
// 0 保留给设备事件，3–6 避开 G HUB 和 HaloBattery 已知的软件 ID。
static HIDPP_SOFTWARE_ID_SEQUENCE: AtomicU8 = AtomicU8::new(0);

#[derive(Default)]
pub(super) struct NativeRead {
    pub(super) battery: Option<(u8, Option<bool>)>,
    pub(super) device_name: Option<&'static str>,
    pub(super) ambiguous: bool,
}

pub(super) fn read(instance: &str, protocol: BatteryProtocol, identify: bool) -> NativeRead {
    if protocol == BatteryProtocol::InphicOm6239 {
        return inphic::read_om6239(instance);
    }
    if protocol == BatteryProtocol::LogitechHidpp20 {
        return read_vendor_collection(instance, 0xff00, HIDPP_REPORT_LEN, |handle| {
            Some(read_hidpp(handle, identify))
        }).unwrap_or_default();
    }
    NativeRead {
        battery: read_battery(instance, protocol),
        ..Default::default()
    }
}

fn read_battery(instance: &str, protocol: BatteryProtocol) -> Option<(u8, Option<bool>)> {
    match protocol {
        BatteryProtocol::CompX => {
            read_vendor_collection(instance, 0xff02, COMPX_REPORT_LEN, read_compx)
        }
        BatteryProtocol::CompXKeyboard => compx_keyboard::read(instance),
        BatteryProtocol::VgnV98Pro => read_v98_pro(instance),
        BatteryProtocol::BeitongKp40e => read_kp40e(instance),
        BatteryProtocol::InphicIn10 => inphic::read_in10(instance),
        BatteryProtocol::InphicOm6239 | BatteryProtocol::LogitechHidpp20 => None,
        BatteryProtocol::EndgameXm2we => xm2we::read(instance),
        BatteryProtocol::HyperXCloudIiCore => hyperx::read_cloud_ii_core(instance),
        BatteryProtocol::HyperXCloudIiiS => hyperx::read_cloud_iii_s(instance),
        BatteryProtocol::HyperXCloudAlpha2 => hyperx::read_cloud_alpha_2(instance),
        BatteryProtocol::SteelSeriesNova7 => steelseries::read_nova_7(instance),
        BatteryProtocol::SteelSeriesNovaElite => steelseries::read_nova_elite(instance),
        BatteryProtocol::MouseFeature83 => feature_mice::read_report_83(instance),
        BatteryProtocol::Vaxee4k => feature_mice::read_vaxee(instance),
        BatteryProtocol::MchoseM7Ultra => mchose::read_m7_ultra(instance),
        BatteryProtocol::MchoseA5ProMax => mchose::read_a5_pro_max(instance),
        BatteryProtocol::AlienwareAw610m => aw610m::read(instance),
        BatteryProtocol::Haute4ds => {
            let mut handle = haute_4ds_collection(instance)?.open_read_only()?;
            let reply = handle.get_feature(0xf9, Instant::now() + Duration::from_millis(350))?;
            parse_haute_4ds(&reply)
        }
    }
}

// VGN HUB 的 Evision 只读电量命令。共用接收器在打开前再次核对产品和报告。
// https://github.com/ferloom/Wireless-Device-Battery-Monitor/blob/64b34d0edbbde8bab4440e606ced49ee2c56f811/src/drivers/evision.rs
fn read_v98_pro(instance: &str) -> Option<(u8, Option<bool>)> {
    use super::receivers::{usb_product_name, V98_PRO_PRODUCT};
    let usb = instance.strip_prefix("usb:")?;
    if !usb.starts_with(r"USB\VID_320F&PID_5088\") || !usb_product_name(usb)?.trim().eq_ignore_ascii_case(V98_PRO_PRODUCT) {
        return None;
    }
    let mut controls = usb_hid::collections(instance).into_iter()
        .filter(|c| (c.usage_page, c.usage) == (0xff1c, 0x0092));
    let control = controls.next()?;
    if controls.next().is_some() || !matches!(control.input_len, 32 | 64)
        || control.input_len != control.output_len
        || !control.supports_report(4, false) || !control.supports_report(4, true)
        || compx_keyboard::any_keyboard_key_pressed() {
        return None;
    }
    let mut handle = control.open()?;
    static SEQUENCE: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(1);
    let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed).to_le_bytes();
    let deadline = Instant::now() + Duration::from_millis(1500);
    if !handle.write(&[4, seq[0], seq[1], 0x1a, 6], deadline) {
        return None;
    }
    while Instant::now() < deadline {
        let reply = handle.read(deadline)?;
        if reply.len() == control.input_len {
            if let Some(value) = parse_v98_pro(&reply, seq) { return Some(value); }
        }
    }
    None
}

fn parse_v98_pro(report: &[u8], seq: [u8; 2]) -> Option<(u8, Option<bool>)> {
    if !report.starts_with(&[4, seq[0], seq[1], 0x1a]) || report.len() < 10
        || !matches!(report[4], 0 | 6) || report[5..7] != [0, 0] || report[7] >= 0xfe
        || report[8] > 100 || report[9] > 2 || (report[8] == 0 && report[9] == 0) {
        return None;
    }
    Some((report[8], Some(report[9] != 0)))
}

// 北通鲲鹏 40 精英版。只向实测接收器的厂商集合发送电量查询，跳过 02 21 / 02 25 状态帧。
// https://github.com/HeyOkay/HaloBattery/issues/945
fn read_kp40e(instance: &str) -> Option<(u8, Option<bool>)> {
    if !instance.starts_with(r"usb:USB\VID_20BC&PID_5195\") { return None; }
    let mut controls = usb_hid::collections(instance).into_iter().filter(|c| {
        (c.interface, c.usage_page, c.usage) == (Some(1), 0xff00, 3)
    });
    let control = controls.next()?;
    if controls.next().is_some() || control.input_len != 64 || control.output_len != 64
        || !control.supports_report(2, false) || !control.supports_report(2, true) {
        return None;
    }
    let mut handle = control.open()?;
    let deadline = Instant::now() + Duration::from_millis(500);
    if !handle.write(&[2, 0x15], deadline) { return None; }
    while Instant::now() < deadline {
        if let Some(reading) = parse_kp40e(&handle.read(deadline)?) {
            return Some(reading);
        }
    }
    None
}

fn parse_kp40e(frame: &[u8]) -> Option<(u8, Option<bool>)> {
    if frame.len() != 64 || !frame.starts_with(&[2, 0x15]) || frame[2] > 100
        || !matches!(frame[4], 0x50 | 0x51) {
        return None;
    }
    Some((frame[2], Some(frame[4] == 0x51)))
}

pub(super) fn haute_4ds_present(instance: &str) -> bool {
    haute_4ds_collection(instance).is_some()
}

fn haute_4ds_collection(instance: &str) -> Option<usb_hid::Collection> {
    // 4DS 的网页配置器使用 F8/F9/FA。原装有线 DualSense 描述符没有这些报告。
    // https://engine.haute42.com/
    // https://github.com/nondebug/dualsense/blob/main/report-descriptor-usb.txt
    let mut matches = usb_hid::collections(instance).into_iter().filter(|c| {
        (c.usage_page, c.usage) == (1, 5)
            && c.feature_len >= 14
            && [0xf8, 0xf9, 0xfa].iter().all(|&id| c.supports_feature(id))
    });
    let collection = matches.next()?;
    matches.next().is_none().then_some(collection)
}

fn parse_haute_4ds(reply: &[u8]) -> Option<(u8, Option<bool>)> {
    let (&level, &charge) = (reply.get(12)?, reply.get(13)?);
    if reply[0] != 0xf9 || level > 100 {
        return None;
    }
    Some(match charge & 0x0f {
        0 => (level, Some(false)),
        1 => (level, Some(true)),
        2 => (100, Some(false)),
        _ => (level, None),
    })
}

#[cfg(test)]
#[test]
fn haute_4ds_status_rejects_empty_controller_and_other_reports() {
    let mut reply = [0u8; 64];
    reply[0] = 0xf9;
    reply[12] = 70;
    reply[13] = 1;
    assert_eq!(parse_haute_4ds(&reply), Some((70, Some(true))));
    reply[12] = 0xff;
    assert_eq!(parse_haute_4ds(&reply), None);
    reply[0] = 0xf8;
    reply[12] = 70;
    assert_eq!(parse_haute_4ds(&reply), None);
}

fn read_vendor_collection<T>(
    instance: &str,
    page: u16,
    report_len: usize,
    read: impl FnOnce(&mut Handle) -> Option<T>,
) -> Option<T> {
    let candidates: Vec<_> = usb_hid::collections(instance)
        .into_iter()
        .filter(|collection| {
            collection.usage_page == page
                && collection.usage == 0x0002
                && collection.input_len >= report_len
                && collection.output_len >= report_len
        })
        .collect();
    // ATK A9 SE 会同时报告 17 和 20 字节的集合，只有前者接受同一 CompX 请求。
    let prefer_exact = page == 0xff02 && candidates.iter().any(|c| c.output_len == report_len);
    let mut candidates = candidates
        .iter()
        .filter(|c| !prefer_exact || c.output_len == report_len);
    let collection = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    read(&mut collection.open()?)
}

fn compx_checksum(bytes: &[u8]) -> u8 {
    bytes
        .iter()
        .fold(0x55_u8, |sum, &byte| sum.wrapping_sub(byte))
}

fn compx_request() -> [u8; COMPX_REPORT_LEN] {
    let mut report = [0; COMPX_REPORT_LEN];
    report[..2].copy_from_slice(&COMPX_QUERY);
    report[16] = compx_checksum(&report[..16]);
    report
}

fn parse_compx(report: &[u8]) -> Option<(u8, Option<bool>)> {
    let report = report.get(..COMPX_REPORT_LEN)?;
    if !report.starts_with(&COMPX_QUERY)
        || report[16] != compx_checksum(&report[..16])
        || report[6] > 100
        || report == compx_request()
    {
        return None;
    }
    Some((report[6], Some(report[7] != 0)))
}

fn read_compx(handle: &mut Handle) -> Option<(u8, Option<bool>)> {
    let deadline = Instant::now() + Duration::from_millis(600);
    if !handle.write(&compx_request(), deadline) {
        return None;
    }
    while Instant::now() < deadline {
        if let Some(reading) = parse_compx(&handle.read(deadline)?) {
            return Some(reading);
        }
    }
    None
}

// HID++ 2.0 帧及功能寻址由罗技公开，统一电量字段参见 OpenLogi 的协议说明。
// https://github.com/Logitech/cpg-docs/blob/master/hidpp20/README.rst
// https://openlogi.org/hidpp/features/x1004-unified-battery
fn hidpp_request(slot: u8, feature: u8, function: u8, software_id: u8, params: &[u8]) -> [u8; 20] {
    let mut request = [0; HIDPP_REPORT_LEN];
    request[..4].copy_from_slice(&[
        HIDPP_LONG_REPORT,
        slot,
        feature,
        (function << 4) | software_id,
    ]);
    request[4..4 + params.len()].copy_from_slice(params);
    request
}

fn hidpp_payload<'a>(response: &'a [u8], request: &[u8; 20]) -> Option<&'a [u8]> {
    let response = response.get(..HIDPP_REPORT_LEN)?;
    response
        .starts_with(&request[..4])
        .then_some(&response[4..])
}

fn hidpp_error(response: &[u8], request: &[u8; 20]) -> bool {
    matches!(response, [HIDPP_LONG_REPORT, slot, 0xff, feature, command, _, ..]
        if *slot == request[1] && *feature == request[2] && *command == request[3])
}

fn query_hidpp(
    handle: &mut Handle,
    receiver_deadline: Instant,
    slot: u8,
    feature: u8,
    function: u8,
    params: &[u8],
) -> Option<[u8; 16]> {
    let deadline = receiver_deadline.min(Instant::now() + HIDPP_REQUEST_TIMEOUT);
    let software_id = 3 + (HIDPP_SOFTWARE_ID_SEQUENCE.fetch_add(1, Ordering::Relaxed) & 0x03);
    let request = hidpp_request(slot, feature, function, software_id, params);
    if Instant::now() >= deadline || !handle.write(&request, deadline) {
        return None;
    }
    while Instant::now() < deadline {
        let response = handle.read(deadline)?;
        if hidpp_error(&response, &request) {
            return None;
        }
        if let Some(payload) = hidpp_payload(&response, &request) {
            return payload.try_into().ok();
        }
    }
    None
}

fn parse_hidpp_battery(capabilities: &[u8; 16], status: &[u8; 16]) -> Option<(u8, Option<bool>)> {
    if capabilities[1] & 0x02 == 0 || status[0] > 100 {
        return None;
    }
    let charging = match status[2] {
        0 | 3 => Some(false),
        1 | 2 | 4 => Some(true),
        _ => None,
    };
    Some((status[0], charging))
}

fn read_hidpp_slot(handle: &mut Handle, deadline: Instant, slot: u8) -> Option<(u8, Option<bool>)> {
    let feature = query_hidpp(handle, deadline, slot, 0, 0, &HIDPP_UNIFIED_BATTERY)?[0];
    if feature == 0 || feature == 0xff {
        return None;
    }
    let capabilities = query_hidpp(handle, deadline, slot, feature, 0, &[])?;
    if capabilities[1] & 0x02 == 0 {
        return None;
    }
    let status = query_hidpp(handle, deadline, slot, feature, 1, &[])?;
    parse_hidpp_battery(&capabilities, &status)
}

// HID++ 0x0005 只读设备名。最多两个分片，名称不完整或型号未知时沿用接收器名称。
fn hidpp_name(mut query: impl FnMut(u8, u8, &[u8]) -> Option<[u8; 16]>) -> Option<&'static str> {
    let feature = query(0, 0, &[0, 5])?[0];
    if feature == 0 || feature == 0xff { return None; }
    let length = usize::from(query(feature, 0, &[])?[0]);
    if !(1..=32).contains(&length) { return None; }
    let mut bytes = [0u8; 32];
    for (index, chunk) in bytes[..length].chunks_mut(16).enumerate() {
        let reply = query(feature, 1, &[(index * 16) as u8])?;
        chunk.copy_from_slice(&reply[..chunk.len()]);
    }
    super::receivers::superlight_name(std::str::from_utf8(&bytes[..length]).ok()?)
}

fn read_hidpp(handle: &mut Handle, identify: bool) -> NativeRead {
    let deadline = Instant::now() + Duration::from_millis(1_200);
    let mut reading = None;
    for slot in 1..=6 {
        if Instant::now() >= deadline {
            break;
        }
        if let Some(current) = read_hidpp_slot(handle, deadline, slot) {
            if reading.replace((slot, current)).is_some() {
                return NativeRead { ambiguous: true, ..Default::default() };
            }
        }
    }
    let Some((slot, battery)) = reading else { return NativeRead::default() };
    // 先完成电量采集，只用本轮剩余时间核对型号，不影响后续轮询。
    let device_name = if identify {
        hidpp_name(|feature, function, params| query_hidpp(handle, deadline, slot, feature, function, params))
    } else { None };
    NativeRead { battery: Some(battery), device_name, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kp40e_skips_status_frames_and_rejects_invalid_battery_data() {
        let mut report=[0;64];
        report[..9].copy_from_slice(&[2,0x15,0x4c,0,0x50,1,0,0xf0,0x0f]);
        assert_eq!(parse_kp40e(&report),Some((76,Some(false))));
        report[4]=0x51;
        assert_eq!(parse_kp40e(&report),Some((76,Some(true))));
        assert_eq!(parse_kp40e(&report[..63]),None);
        for (index,value) in [(0,1),(1,0x21),(1,0x25),(2,101),(4,0)] {
            let mut invalid=report;
            invalid[index]=value;
            assert_eq!(parse_kp40e(&invalid),None);
        }
    }

    #[test]
    fn v98_pro_accepts_only_matching_battery_replies() {
        let mut reply=[0u8;64];
        reply[..5].copy_from_slice(&[4,0,0,0x1a,6]);
        let parse=|r:&[u8]|parse_v98_pro(r,[0,0]);
        assert_eq!(parse(&reply),None,"请求回显");
        reply[8]=93;
        assert_eq!(parse(&reply),Some((93,Some(false))));
        assert_eq!(parse(&reply[..9]),None);
        reply[9]=2;
        assert_eq!(parse(&reply[..32]),Some((93,Some(true))));
        for (index,value) in [(0,5),(1,1),(3,0x1b),(4,5),(7,0xff),(8,101),(8,0xff),(9,3)] {
            let mut invalid=reply;
            invalid[index]=value;
            assert_eq!(parse(&invalid),None);
        }
    }

    #[test]
    fn compx_reads_captured_receiver_and_charging_reports() {
        // HaloBattery 的 Pulsar X2 CrazyLight Mini 原机样本覆盖同一 CompX 帧格式。
        // https://github.com/HeyOkay/HaloBattery/blob/15a73ac4d88435a771b0060b28171733a43dab06/tests/test_pulsar.py#L104
        let receiver = [
            0x08, 0x04, 0, 0, 0, 2, 0x14, 0, 0x0d, 0xea, 0, 0, 0, 0, 0, 0, 0x3c,
        ];
        let charging = [
            0x08, 0x04, 0, 0, 0, 2, 0x19, 1, 0x0e, 0x52, 0, 0, 0, 0, 0, 0, 0xcd,
        ];
        // 3554:F505 接收器回包。
        // https://github.com/HeyOkay/HaloBattery/issues/323#issuecomment-6665645669
        let dragonfly = [
            0x08, 0x04, 0, 0, 0, 2, 0x19, 0, 0x0e, 0x46, 0, 0, 0, 0, 0, 0, 0xda,
        ];
        // ATK A9 SE 原装接收器，HaloBattery #347。
        let atk = [
            0x08, 0x04, 0, 0, 0, 2, 0x23, 0, 0x0e, 0x23, 0, 0, 0, 0, 0, 0, 0xf3,
        ];
        assert_eq!(
            compx_request(),
            [0x08, 0x04, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x49]
        );
        assert_eq!(parse_compx(&receiver), Some((20, Some(false))));
        assert_eq!(parse_compx(&charging), Some((25, Some(true))));
        assert_eq!(parse_compx(&dragonfly), Some((25, Some(false))));
        assert_eq!(parse_compx(&atk), Some((35, Some(false))));
        assert_eq!(parse_compx(&receiver[..16]), None);
        let mut invalid = receiver;
        invalid[16] ^= 0x01;
        assert_eq!(parse_compx(&invalid), None);
    }

    #[test]
    fn compx_distinguishes_real_zero_from_invalid_level() {
        let mut response = compx_request();
        assert_eq!(parse_compx(&response), None);
        response[5] = 2;
        response[16] = 0x47;
        assert_eq!(parse_compx(&response), Some((0, Some(false))));
        response[6] = 101;
        response[16] = 0xe2;
        assert_eq!(parse_compx(&response), None);
    }

    #[test]
    fn hidpp_model_requires_complete_known_pairing_name() {
        let model = |name: &[u8], missing_tail: bool| {
            hidpp_name(|feature, function, params| {
                let mut reply = [0u8; 16];
                match (feature, function, params) {
                    (0, 0, [0, 5]) => reply[0] = 7,
                    (7, 0, []) => reply[0] = name.len() as u8,
                    (7, 1, [offset]) => {
                        if missing_tail && *offset > 0 { return None; }
                        let rest = &name[usize::from(*offset)..];
                        let len = rest.len().min(16);
                        reply[..len].copy_from_slice(&rest[..len]);
                    }
                    _ => panic!("意外的型号查询"),
                }
                Some(reply)
            })
        };
        assert_eq!(model(b"PRO X SUPERLIGHT 2", false), Some("罗技 G PRO X SUPERLIGHT 2"));
        assert_eq!(model(b"G PRO X SUPERLIGHT 2 DEX", false), Some("罗技 G PRO X SUPERLIGHT 2 DEX"));
        assert_eq!(model(b"G PRO X SUPERLIGHT 2 DEX", true), None);
        assert_eq!(model(b"LIGHTSPEED Receiver", false), None);
        assert_eq!(model(&[b'G'; 33], false), None);
        assert_eq!(hidpp_name(|_, _, _| None), None);
        assert_eq!(hidpp_name(|feature, _, _| {
            assert_eq!(feature, 0);
            Some([0xff; 16])
        }), None);
    }

    #[test]
    fn hidpp_requires_matching_slot_feature_function_and_software_id() {
        let request = hidpp_request(1, 0, 0, 0x0b, &HIDPP_UNIFIED_BATTERY);
        assert_eq!(request[..6], [0x11, 1, 0, 0x0b, 0x10, 0x04]);
        let mut response = request;
        response[4] = 7;
        assert_eq!(hidpp_payload(&response, &request).unwrap()[0], 7);
        assert_eq!(hidpp_payload(&response[..19], &request), None);
        for index in 0..4 {
            let mut other = response;
            other[index] ^= 0x01;
            assert_eq!(hidpp_payload(&other, &request), None);
        }
        assert!(hidpp_error(&[0x11, 1, 0xff, 0, 0x0b, 8], &request));
        assert!(!hidpp_error(&[0x11, 1, 0xff, 0, 0x0a, 8], &request));
    }

    #[test]
    fn hidpp_does_not_turn_coarse_level_or_error_into_zero() {
        let mut capabilities = [0; 16];
        let mut status = [0; 16];
        status[1] = 1;
        assert_eq!(parse_hidpp_battery(&capabilities, &status), None);
        capabilities[1] = 0x02;
        assert_eq!(
            parse_hidpp_battery(&capabilities, &status),
            Some((0, Some(false)))
        );
        status[0] = 101;
        assert_eq!(parse_hidpp_battery(&capabilities, &status), None);
        status[0] = 84;
        status[2] = 1;
        assert_eq!(
            parse_hidpp_battery(&capabilities, &status),
            Some((84, Some(true)))
        );
        status[2] = 7;
        assert_eq!(
            parse_hidpp_battery(&capabilities, &status),
            Some((84, None))
        );
    }
}
