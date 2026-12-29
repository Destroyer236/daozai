//! 独立于 USB 枚举查询电量。每个查询的回包只归入发起查询时的设备记录。
use super::compat::{builtin_receivers, BatteryProtocol, Package};
use super::{usb_battery_protocols, BatteryReading, BatterySource, Device, DeviceKind, FRESH_FOR};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        mpsc::{self, Receiver, TryRecvError},
        Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const MAX_READS: usize = 4;
const POLL_INTERVAL: Duration = Duration::from_secs(60);
// CompX 的 0x4A 会重置键盘的休眠计时。即使鼠标一直在动，也留足两分钟休眠的余量。
const COMPX_KEYBOARD_INTERVAL: Duration = Duration::from_secs(150);
const RETRY_INTERVAL: Duration = Duration::from_secs(20);

type Read = fn(&str, BatteryProtocol, bool) -> usb_battery_protocols::NativeRead;

#[derive(Default)]
struct TargetUpdate {
    reading: Option<BatteryReading>,
    device_name: Option<&'static str>,
    ambiguous: bool,
}

// 页面启停也不能让同一个物理实例同时收发两组请求。
static ACTIVE_READS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub(super) fn is_reading(id: &str) -> bool {
    ACTIVE_READS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .contains(id)
}

struct ReadSlot(String);

impl ReadSlot {
    fn acquire(id: &str) -> Option<Self> {
        let mut active = ACTIVE_READS
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if active.len() >= MAX_READS || active.contains(id) {
            return None;
        }
        active.insert(id.to_owned());
        Some(Self(id.to_owned()))
    }
}

impl Drop for ReadSlot {
    fn drop(&mut self) {
        ACTIVE_READS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.0);
    }
}

/// 只有能确认设备类型的协议才提供图标。
fn native_icon_kind(protocol: BatteryProtocol, id: &str) -> Option<DeviceKind> {
    use BatteryProtocol::*;
    match protocol {
        CompXKeyboard | VgnV98Pro => Some(DeviceKind::Keyboard),
        Haute4ds | BeitongKp40e => Some(DeviceKind::Gamepad),
        InphicIn10 | InphicOm6239 | EndgameXm2we | MouseFeature83 | Vaxee4k | MchoseM7Ultra | MchoseA5ProMax
        | AlienwareAw610m => {
            Some(DeviceKind::Mouse)
        }
        HyperXCloudIiCore | HyperXCloudIiiS | HyperXCloudAlpha2 | SteelSeriesNova7 | SteelSeriesNovaElite => {
            Some(DeviceKind::Headphones)
        }
        CompX => match id.strip_prefix("usb:USB\\")?.split_once('\\')?.0 {
            "VID_373B&PID_11D9" | "VID_373B&PID_1278" => Some(DeviceKind::Mouse),
            _ => None,
        },
        LogitechHidpp20 => None,
    }
}

struct Target {
    protocol: BatteryProtocol,
    next_read: Instant,
    match_started: Option<Instant>,
    task: Option<Receiver<TargetUpdate>>,
    reading: Option<BatteryReading>,
    device_name: Option<&'static str>,
    receiver_label: Option<(String, Option<DeviceKind>)>,
}

impl Target {
    fn new(protocol: BatteryProtocol, now: Instant) -> Self {
        Self {
            protocol,
            next_read: now,
            match_started: None,
            task: None,
            reading: None,
            device_name: None,
            receiver_label: None,
        }
    }

    fn retry(&mut self, now: Instant) {
        self.next_read = self.match_started.and_then(|start| super::match_retry(start, now))
            .unwrap_or_else(|| {
                self.match_started = None;
                now + RETRY_INTERVAL
            });
    }

    fn defer_idle_keyboard(&mut self, now: Instant, idle_seconds: fn() -> f64) -> bool {
        if self.protocol != BatteryProtocol::CompXKeyboard || self.match_started.is_some() || idle_seconds() < 30.0 {
            return false;
        }
        self.next_read = now + RETRY_INTERVAL;
        true
    }

    fn collect(&mut self, now: Instant) {
        let Some(task) = &self.task else { return };
        let result = match task.try_recv() {
            Ok(update) => update,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => TargetUpdate::default(),
        };
        self.task = None;
        let fresh = result.reading.as_ref().is_some_and(|r| {
            self.match_started.is_none_or(|start| r.observed >= start)
        });
        if fresh {
            self.match_started = None;
            self.next_read = now + if self.protocol == BatteryProtocol::CompXKeyboard {
                COMPX_KEYBOARD_INTERVAL
            } else {
                POLL_INTERVAL
            };
        } else {
            self.retry(now);
        }
        // 单次漏读沿用原始时间，poll 仍按 FRESH_FOR 过期。换设备时不能沿用旧值。
        if result.ambiguous || result.reading.is_some() || result.device_name.is_some() && result.device_name != self.device_name {
            self.reading = result.reading;
        }
        if result.ambiguous || result.device_name.is_some() {
            self.device_name = result.device_name;
        }
    }
}

pub(super) struct Poller {
    targets: BTreeMap<String, Target>,
    read: Read,
}

impl Poller {
    pub(super) fn new() -> Self {
        Self {
            targets: BTreeMap::new(),
            read: usb_battery_protocols::read,
        }
    }

    pub(super) fn sync(
        &mut self,
        devices: &[Device],
        pack: Option<&Package>,
        now: Instant,
        enhancement_available: bool,
    ) {
        let mut previous = std::mem::take(&mut self.targets);
        for device in devices {
            let Some(hardware) = device
                .id
                .strip_prefix("usb:USB\\")
                .and_then(|instance| instance.split_once('\\'))
                .map(|(hardware, _)| hardware)
            else {
                continue;
            };
            let protocol = if hardware == "VID_054C&PID_0CE6" {
                // 枚举已校验过该物理实例是 Haute 4DS，原装有线手柄不会进入此处。
                Some(BatteryProtocol::Haute4ds)
            } else if hardware == "VID_20BC&PID_5195" {
                Some(BatteryProtocol::BeitongKp40e)
            } else if hardware == "VID_320F&PID_5088" && device.name == super::receivers::V98_PRO_RECEIVER {
                Some(BatteryProtocol::VgnV98Pro)
            } else {
                builtin_receivers()
                    .battery_protocol(hardware)
                    .or_else(|| pack?.battery_protocol(hardware))
            };
            let Some(protocol) = protocol else { continue };
            // FA65 是共用接收器。增强组件已经按本体报告区分了其他型号，优先让它采集。
            if enhancement_available && protocol == BatteryProtocol::InphicIn10 {
                continue;
            }
            let mut target = previous
                .remove(&device.id)
                .filter(|old| old.protocol == protocol)
                .unwrap_or_else(|| Target::new(protocol, now));
            // 新枚举的名称和图标优先于上次扫描的快照。
            target.receiver_label = None;
            self.targets.insert(device.id.clone(), target);
        }
    }

    pub(super) fn refresh(&mut self, now: Instant) {
        for target in self.targets.values_mut() {
            target.match_started = Some(now);
            target.next_read = now;
        }
    }

    pub(super) fn protocol(&self, id: &str) -> Option<BatteryProtocol> {
        self.targets.get(id).map(|target| target.protocol)
    }

    pub(super) fn target_ids(&self) -> impl Iterator<Item = &str> {
        self.targets.keys().map(String::as_str)
    }

    pub(super) fn invalidate(&mut self, id: &str) {
        if let Some(target) = self.targets.get_mut(id) {
            let now = Instant::now();
            let match_started = target.match_started.filter(|start| now < *start + super::MATCH_WINDOW);
            *target = Target { match_started, ..Target::new(target.protocol, now) };
        }
    }

    pub(super) fn poll(
        &mut self,
        devices: &mut [Device],
        now: Instant,
        blocked: impl Fn(&str) -> bool,
    ) {
        for device in devices {
            if let Some(target) = self.targets.get_mut(&device.id) {
                target.collect(now);
                if let Some(name) = target.device_name {
                    if device.name != name {
                        let previous = std::mem::replace(&mut device.name, name.into());
                        target.receiver_label.get_or_insert((previous, device.receiver_icon_kind));
                        device.receiver_icon_kind = super::receivers::named_device_kind(name).or(device.receiver_icon_kind);
                    }
                } else if let Some((name, kind)) = target.receiver_label.take() {
                    device.name = name;
                    device.receiver_icon_kind = kind;
                }
                device.reading = target
                    .reading
                    .as_ref()
                    .filter(|reading| now.saturating_duration_since(reading.observed) <= FRESH_FOR)
                    .cloned();
                device.battery = device.reading.as_ref().map(|reading| reading.percent);
                device.receiver_icon_kind = device
                    .receiver_icon_kind
                    .or_else(|| native_icon_kind(target.protocol, &device.id));
                if target.task.is_none() && now >= target.next_read && !blocked(&device.id) {
                    if target.defer_idle_keyboard(now, crate::system::idle_seconds) {
                        continue;
                    }
                    let Some(slot) = ReadSlot::acquire(&device.id) else {
                        continue;
                    };
                    let (tx, rx) = mpsc::channel();
                    let (protocol, read) = (target.protocol, self.read);
                    let identify = device.reading.is_none() && device.id.starts_with(r"usb:USB\VID_046D&PID_C54D\");
                    let worker = thread::Builder::new()
                        .name("daozai-usb-battery".into())
                        .spawn(move || {
                            let result = read(&slot.0, protocol, identify);
                            let reading = result
                                .battery
                                .filter(|(percent, _)| *percent <= 100)
                                .map(|(percent, charging)| {
                                    BatteryReading::new(
                                        percent,
                                        BatterySource::UsbReceiver,
                                        Instant::now(),
                                        charging,
                                    )
                                });
                            let _ = tx.send(TargetUpdate {
                                reading,
                                device_name: result.device_name,
                                ambiguous: result.ambiguous,
                            });
                            drop(slot);
                        });
                    if worker.is_ok() {
                        target.task = Some(rx);
                    } else {
                        target.retry(now);
                    }
                }
            } else {
                device.battery = None;
                device.reading = None;
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn native_receiver_fixture(hardware: &str, level: u8) -> Device {
    let now = Instant::now();
    let id = format!(r"usb:USB\{hardware}\FIXTURE");
    let mut device = Device {
        name: builtin_receivers().receiver_name(hardware).unwrap().into(),
        id: id.clone(),
        kind: DeviceKind::Receiver24G,
        ..Device::default()
    };
    let mut battery = Poller::new();
    battery.sync(std::slice::from_ref(&device), None, now, false);
    let (tx, rx) = mpsc::channel();
    battery.targets.get_mut(&id).unwrap().task = Some(rx);
    tx.send(TargetUpdate {
        reading: Some(BatteryReading::new(
            level, BatterySource::UsbReceiver, now, Some(false),
        )),
        ..Default::default()
    }).unwrap();
    battery.poll(std::slice::from_mut(&mut device), now, |_| true);
    device
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lightspeed_only_queries_listed_receivers_with_unambiguous_ids() {
        let mut poller = Poller::new();
        let devices: Vec<_> = ["C539", "C53D", "C541", "C545", "C547", "C54D", "C53F", "C543", "C548"]
            .into_iter().map(|pid| Device {
                id: format!(r"usb:USB\VID_046D&PID_{pid}\FIXTURE"),
                kind: DeviceKind::Receiver24G,
                ..Default::default()
            }).collect();
        poller.sync(&devices, None, Instant::now(), false);
        for device in &devices[..6] {
            assert_eq!(poller.protocol(&device.id), Some(BatteryProtocol::LogitechHidpp20), "{}", device.id);
        }
        for device in &devices[6..] {
            assert_eq!(poller.protocol(&device.id), None, "{}", device.id);
        }
    }

    #[test]
    fn hidpp_paired_mouse_uses_verified_model_and_clears_it_on_unplug() {
        let now = Instant::now();
        let id = r"usb:USB\VID_046D&PID_C54D\MODEL";
        let device = Device { id: id.into(), kind: DeviceKind::Receiver24G, ..Default::default() };
        let mut devices = [device.clone()];
        let mut poller = Poller::new();
        poller.sync(&devices, None, now, false);
        let (tx, rx) = mpsc::channel();
        poller.targets.get_mut(id).unwrap().task = Some(rx);
        tx.send(TargetUpdate {
            reading: Some(BatteryReading::new(63, BatterySource::UsbReceiver, now, Some(false))),
            device_name: Some("罗技 G PRO X SUPERLIGHT 2"),
            ..Default::default()
        }).unwrap();
        poller.poll(&mut devices, now, |_| true);
        assert_eq!(devices[0].name, "罗技 G PRO X SUPERLIGHT 2");
        assert_eq!(devices[0].icon_kind(), DeviceKind::Mouse);
        assert_eq!(devices[0].battery, Some(63));
        poller.invalidate(id);
        devices[0] = device;
        poller.poll(&mut devices, now, |_| true);
        assert_eq!(devices[0].icon_kind(), DeviceKind::Receiver24G);
        assert!(devices[0].battery.is_none());
        assert!(devices[0].name.is_empty());
    }

    #[test]
    fn hidpp_multiple_slots_clear_previous_single_device_sample() {
        let now = Instant::now();
        let id = r"usb:USB\VID_046D&PID_C54D\MULTI";
        let mut devices = [Device {
            id: id.into(), name: "罗技 LIGHTSPEED 接收器".into(),
            kind: DeviceKind::Receiver24G, ..Default::default()
        }];
        let mut poller = Poller::new();
        poller.sync(&devices, None, now, false);
        let target = poller.targets.get_mut(id).unwrap();
        target.reading = Some(BatteryReading::new(79, BatterySource::UsbReceiver, now, None));
        target.device_name = Some("罗技 G PRO X SUPERLIGHT 2");
        poller.poll(&mut devices, now, |_| true);
        assert_eq!(devices[0].icon_kind(), DeviceKind::Mouse);
        let (tx, rx) = mpsc::channel();
        poller.targets.get_mut(id).unwrap().task = Some(rx);
        tx.send(TargetUpdate { ambiguous: true, ..Default::default() }).unwrap();
        poller.poll(&mut devices, now + POLL_INTERVAL, |_| true);
        assert_eq!(devices[0].name, "罗技 LIGHTSPEED 接收器");
        assert_eq!(devices[0].icon_kind(), DeviceKind::Receiver24G);
        assert!(devices[0].reading.is_none() && devices[0].battery.is_none());
    }

    #[test]
    fn missed_native_poll_keeps_the_sample_only_until_its_original_expiry() {
        let start = Instant::now();
        let id = r"usb:USB\VID_046D&PID_C54D\TEST";
        let mut devices = [Device { id:id.into(), kind:DeviceKind::Receiver24G, ..Default::default() }];
        let mut poller = Poller::new();
        poller.sync(&devices, None, start, false);
        let target = poller.targets.get_mut(id).unwrap();
        target.reading = Some(BatteryReading::new(0, BatterySource::UsbReceiver, start, Some(false)));
        let (tx, rx) = mpsc::channel();
        target.task = Some(rx);
        tx.send(TargetUpdate::default()).unwrap();
        let missed = start + POLL_INTERVAL;
        poller.poll(&mut devices, missed, |_| true);
        assert_eq!(devices[0].battery, Some(0));
        assert_eq!(devices[0].reading.as_ref().unwrap().observed, start);
        assert_eq!(poller.targets[id].next_read, missed + RETRY_INTERVAL);
        poller.poll(&mut devices, start + FRESH_FOR + Duration::from_millis(1), |_| true);
        assert!(devices[0].reading.is_none() && devices[0].battery.is_none());
    }

    #[test]
    fn compx_keyboard_poll_leaves_room_for_sleep_even_with_mouse_activity() {
        let now = Instant::now();
        let mut target = Target::new(BatteryProtocol::CompXKeyboard, now);
        let (tx, rx) = mpsc::channel();
        target.task = Some(rx);
        tx.send(TargetUpdate {
            reading: Some(BatteryReading::new(68, BatterySource::UsbReceiver, now, Some(false))),
            ..Default::default()
        }).unwrap();
        target.collect(now);
        assert!(target.next_read > now + Duration::from_secs(130));
        assert!(target.next_read < now + FRESH_FOR);
        let due = target.next_read;
        assert!(target.defer_idle_keyboard(due, || 30.0));
        assert_eq!(target.next_read, due + RETRY_INTERVAL);
        assert!(!target.defer_idle_keyboard(target.next_read, || 0.5));
        target.match_started = Some(due);
        assert!(!target.defer_idle_keyboard(due, || 45.0));
        assert!(!Target::new(BatteryProtocol::CompX, now).defer_idle_keyboard(due, || 60.0));
        assert_eq!(target.reading.unwrap().observed, now);
    }

    #[test]
    fn kp40e_only_routes_the_confirmed_receiver_to_native_battery() {
        let devices = ["5195", "5194", "5195&MI_01"].map(|pid| Device {
            id: format!(r"usb:USB\VID_20BC&PID_{pid}\TEST"), ..Default::default()
        });
        let mut poller = Poller::new();
        poller.sync(&devices, None, Instant::now(), true);
        assert_eq!(poller.target_ids().collect::<Vec<_>>(), [devices[0].id.as_str()]);
        let protocol = poller.protocol(&devices[0].id).unwrap();
        assert_eq!(native_icon_kind(protocol, &devices[0].id), Some(DeviceKind::Gamepad));
        assert!(builtin_receivers().receiver_name("VID_20BC&PID_5195").is_some());
    }

    #[test]
    fn smart_match_retries_every_native_protocol_until_a_fresh_level() {
        use BatteryProtocol::*;
        let start = Instant::now();
        let retry = start + Duration::from_secs(3);
        let end = start + super::super::MATCH_WINDOW;
        let mut poller = Poller::new();
        for protocol in [CompX, CompXKeyboard, VgnV98Pro, InphicIn10, InphicOm6239,
            LogitechHidpp20, EndgameXm2we, HyperXCloudIiCore, HyperXCloudIiiS,
            HyperXCloudAlpha2, SteelSeriesNova7, SteelSeriesNovaElite, MouseFeature83,
            Vaxee4k, MchoseM7Ultra, MchoseA5ProMax, Haute4ds, BeitongKp40e, AlienwareAw610m] {
            poller.targets.insert(format!("{protocol:?}"), Target::new(protocol, start));
        }
        let complete = |target: &mut Target, now, reading| {
            let (tx, rx) = mpsc::channel();
            target.task = Some(rx);
            tx.send(TargetUpdate { reading, ..Default::default() }).unwrap();
            target.collect(now);
        };
        poller.refresh(start);
        for target in poller.targets.values_mut() {
            complete(target, start, None);
            assert_eq!(target.next_read, retry, "{:?}", target.protocol);
            let old = BatteryReading::new(83, BatterySource::UsbReceiver, start - Duration::from_secs(1), None);
            complete(target, retry, Some(old));
            assert!(target.next_read < end);
            let fresh = BatteryReading::new(0, BatterySource::UsbReceiver, retry, None);
            complete(target, retry, Some(fresh));
            let interval = if target.protocol == CompXKeyboard { COMPX_KEYBOARD_INTERVAL } else { POLL_INTERVAL };
            assert_eq!(target.next_read, retry + interval);
        }
        poller.refresh(retry);
        poller.invalidate("CompXKeyboard");
        let other = poller.targets.get_mut("CompX").unwrap();
        complete(other, retry, Some(BatteryReading::new(90, BatterySource::UsbReceiver, retry, None)));
        let target = poller.targets.get_mut("CompXKeyboard").unwrap();
        assert_eq!(target.match_started, Some(retry));
        assert!(target.reading.is_none());
        complete(target, end - Duration::from_secs(1), None);
        assert!(target.next_read <= retry + super::super::MATCH_WINDOW);
        target.reading = Some(BatteryReading::new(45, BatterySource::UsbReceiver, start, None));
        complete(target, end + Duration::from_millis(2500), None);
        assert_eq!(target.reading.as_ref().unwrap().observed, start);
        assert!(target.next_read > retry + super::super::MATCH_WINDOW);
        assert_eq!(poller.targets["CompX"].next_read, retry + POLL_INTERVAL);
        let target = poller.targets.get_mut("CompXKeyboard").unwrap();
        complete(target, end + Duration::from_secs(3), None);
        assert_eq!(target.next_read, end + Duration::from_secs(3) + RETRY_INTERVAL);
        let mut idle = Target::new(CompX, start);
        complete(&mut idle, start, None);
        assert_eq!(idle.next_read, start + RETRY_INTERVAL);
    }

    #[test]
    fn plugin_mapping_enables_battery_and_unplug_discards_previous_read() {
        let mut devices = vec![Device {
            id: r"usb:USB\VID_3554&PID_F58A\RECEIVER".into(),
            ..Default::default()
        }];
        let package = Package::parse(
            br#"{
            "id":"daozai.wireless-receivers","api_version":2,"version":"1.1.0",
            "receivers":[{"vid":"3554","pid":"F58A","name":"VXE R1","battery_protocol":"compx"}]
        }"#,
        )
        .unwrap();
        let id = devices[0].id.clone();
        let now = Instant::now();
        let mut battery = Poller::new();
        battery.read = |_, _, _| usb_battery_protocols::NativeRead::default();
        battery.sync(&devices, None, now, false);
        assert!(battery.targets.is_empty());
        battery.sync(&devices, Some(&package), now, false);
        let (tx, rx) = mpsc::channel();
        battery.targets.get_mut(&id).unwrap().task = Some(rx);
        tx.send(TargetUpdate {
            reading: Some(BatteryReading::new(
                0,
                BatterySource::UsbReceiver,
                now,
                Some(false),
            )),
            ..Default::default()
        })
        .unwrap();
        battery.poll(&mut devices, now, |_| false);
        assert_eq!(devices[0].battery, Some(0));
        let (late_tx, late_rx) = mpsc::channel();
        battery.targets.get_mut(&id).unwrap().task = Some(late_rx);
        battery.sync(&[], Some(&package), now, false);
        battery.sync(&devices, Some(&package), now, false);
        assert!(late_tx.send(TargetUpdate::default()).is_err());
        battery.poll(&mut devices, now, |_| false);
        assert_eq!(devices[0].battery, None);
        battery.sync(&devices, None, now, false);
        assert!(battery.targets.is_empty());
    }

    #[test]
    fn native_receiver_icons_survive_without_fresh_battery() {
        use DeviceKind::{Headphones, Keyboard, Mouse, Receiver24G};
        let now = Instant::now();
        let mut battery = Poller::new();
        let mut devices: Vec<_> = [
            "VID_258A&PID_01BB",
            "VID_373B&PID_11D9",
            "VID_373B&PID_1278",
            "VID_046D&PID_C547",
            "VID_046D&PID_C548",
        ].iter().map(|id| Device {
            id: format!(r"usb:USB\{id}\FIXTURE"),
            kind: Receiver24G,
            ..Default::default()
        }).collect();
        // Resolve the real host catalog, then pass results through Poller::poll,
        // the same dispatch that feeds list, detail, and resident rendering.
        battery.sync(&devices, None, now, false);
        for (device, level) in devices.iter().zip([Some(50), Some(95), Some(0), Some(63), None]) {
            if let Some(level) = level {
                let (tx, rx) = mpsc::channel();
                battery.targets.get_mut(&device.id).unwrap().task = Some(rx);
                tx.send(TargetUpdate {
                    reading: Some(BatteryReading::new(
                        level,
                        BatterySource::UsbReceiver,
                        now,
                        Some(level == 50),
                    )),
                    ..Default::default()
                })
                .unwrap();
            } else {
                assert!(!battery.targets.contains_key(&device.id));
            }
        }
        battery.poll(&mut devices, now, |_| true);
        for (device, (level, icon)) in devices.iter().zip([
            (Some(50), Keyboard),
            (Some(95), Mouse),
            (Some(0), Mouse),
            (Some(63), Receiver24G),
            (None, Receiver24G),
        ]) {
            assert_eq!(device.kind, Receiver24G);
            assert_eq!(device.battery, level);
            assert_eq!(device.icon_kind(), icon, "{}", device.id);
        }
        assert_eq!(devices[0].reading.as_ref().unwrap().charging, Some(true));

        battery.poll(&mut devices, now + FRESH_FOR + Duration::from_secs(1), |_| true);
        assert!(devices.iter().all(|device| device.battery.is_none()));
        assert_eq!(
            devices.iter().map(Device::icon_kind).collect::<Vec<_>>(),
            [Keyboard, Mouse, Mouse, Receiver24G, Receiver24G],
        );

        assert_eq!(native_icon_kind(BatteryProtocol::HyperXCloudIiiS, ""), Some(Headphones));
        assert_eq!(native_icon_kind(BatteryProtocol::CompX, r"usb:USB\VID_FFFF&PID_0001\FIXTURE"), None);
    }

    #[test]
    fn aw610m_uses_its_own_protocol_even_with_legacy_compatibility_entries() {
        let device = Device {
            id: r"usb:USB\VID_0461&PID_4EC0\FIXTURE".into(),
            kind: DeviceKind::Receiver24G,
            ..Default::default()
        };
        let expected = builtin_receivers().battery_protocol("VID_0461&PID_4EC0")
            .expect("AW610M 应有内置电量协议");
        assert_eq!(expected, BatteryProtocol::AlienwareAw610m);
        let mut poller = Poller::new();
        let now = Instant::now();
        poller.sync(std::slice::from_ref(&device), None, now, false);
        assert_eq!(poller.targets[&device.id].protocol, expected);
        for old_protocol in ["compx", "mouse-feature-83"] {
            let manifest = format!(r#"{{
                "id":"daozai.wireless-receivers","api_version":2,"version":"1.5.14",
                "receivers":[{{"vid":"0461","pid":"4EC0","name":"Alienware AW610M","battery_protocol":"{old_protocol}"}}]
            }}"#);
            let pack = Package::parse(manifest.as_bytes()).unwrap();
            poller.sync(std::slice::from_ref(&device), Some(&pack), now, true);
            assert_eq!(poller.targets[&device.id].protocol, expected);
        }
    }

    #[test]
    fn usb_battery_keeps_shared_fa65_with_its_existing_enhanced_reader() {
        let devices = [Device {
            id: r"usb:USB\VID_1D57&PID_FA65\RECEIVER".into(),
            ..Device::default()
        }];
        let mut battery = Poller::new();
        let now = Instant::now();
        battery.sync(&devices, None, now, false);
        assert_eq!(battery.target_ids().count(), 1);
        battery.sync(&devices, None, now, true);
        assert_eq!(battery.target_ids().count(), 0);
        battery.sync(&devices, None, now, false);
        assert_eq!(battery.target_ids().count(), 1);
    }

    #[test]
    fn om6239_poller_updates_model_name_mouse_icon_and_battery() {
        let now = Instant::now();
        let id = r"usb:USB\VID_32C2&PID_0027\FIXTURE";
        let mut devices = vec![Device {
            id: id.into(),
            name: "英菲克 2.4G 键鼠接收器".into(),
            kind: DeviceKind::Receiver24G,
            ..Default::default()
        }];
        let mut battery = Poller::new();
        battery.sync(&devices, None, now, false);
        assert_eq!(battery.target_ids().count(), 1);
        let (tx, rx) = mpsc::channel();
        battery.targets.get_mut(id).unwrap().task = Some(rx);
        tx.send(TargetUpdate {
            reading: Some(BatteryReading::new(
                50,
                BatterySource::UsbReceiver,
                now,
                Some(false),
            )),
            device_name: Some("英菲克 INX SE"),
            ..Default::default()
        })
        .unwrap();
        battery.poll(&mut devices, now, |_| true);
        assert_eq!(devices[0].name, "英菲克 INX SE");
        assert_eq!(devices[0].battery, Some(50));
        assert_eq!(devices[0].icon_kind(), DeviceKind::Mouse);

        battery.poll(&mut devices, now + FRESH_FOR + Duration::from_secs(1), |_| true);
        assert_eq!(devices[0].name, "英菲克 INX SE");
        assert_eq!(devices[0].battery, None);
        // 过期只隐藏电量，识别到的鼠标仍保留型号和图标。
        assert_eq!(devices[0].icon_kind(), DeviceKind::Mouse);
    }

    #[test]
    fn usb_battery_slot_stays_reserved_until_the_old_query_exits() {
        let id = r"usb:USB\VID_3554&PID_F58A\SLOT";
        let previous = ReadSlot::acquire(id).unwrap();
        assert!(ReadSlot::acquire(id).is_none());
        assert!(ReadSlot::acquire(r"usb:USB\VID_3554&PID_F58A\OTHER").is_some());
        drop(previous);
        assert!(ReadSlot::acquire(id).is_some());
    }
}
