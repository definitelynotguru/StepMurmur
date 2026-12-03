//! Global push-to-talk hotkeys read from evdev, which is the only way to see keys globally on
//! Wayland. The key logic lives in the pure [`HotkeyRecognizer`] so it is testable without
//! `/dev/input`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use evdev::{Device, EventType, KeyCode};

pub const DEFAULT_DICTATE_KEY: u16 = 100;
pub const DEFAULT_VOICE_EDIT_KEY: u16 = 97;
pub const KEY_ESC: u16 = 1;

/// Selectable push-to-talk keys, ordered as they appear in the settings UI.
pub const HOTKEY_PRESETS: &[(&str, u16)] = &[
    ("Right Alt", DEFAULT_DICTATE_KEY),
    ("Right Ctrl", DEFAULT_VOICE_EDIT_KEY),
    ("Right Super", 126),
    ("Caps Lock", 58),
    ("Pause / Break", 119),
    ("Scroll Lock", 70),
    ("F13", 183),
];

/// How long a press may last to count as a tap.
const TAP_MAX: Duration = Duration::from_millis(250);
/// How soon a second tap must land after the first release to toggle hands-free.
const DOUBLE_TAP_GAP: Duration = Duration::from_millis(360);
const RESCAN_INTERVAL: Duration = Duration::from_secs(5);
const DRAIN_TIMEOUT: Duration = Duration::from_millis(150);

const VALUE_RELEASE: i32 = 0;
const VALUE_PRESS: i32 = 1;
const VALUE_REPEAT: i32 = 2;

pub fn hotkey_name(code: u16) -> String {
    match HOTKEY_PRESETS.iter().find(|(_, preset)| *preset == code) {
        Some((name, _)) => (*name).to_owned(),
        None => format!("Key {code}"),
    }
}

/// What the recognizer asks the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotkeyEvent {
    DictatePttDown,
    DictatePttUp,
    DictateHandsFreeToggle,
    VoiceEditPttDown,
    VoiceEditPttUp,
    Cancel,
    Status(String),
}

/// One evdev key transition, with the timestamp used for tap timing.
#[derive(Clone, Copy, Debug)]
pub struct KeyEvent {
    pub code: u16,
    /// evdev value: 0 release, 1 press, 2 autorepeat.
    pub value: i32,
    pub at: Instant,
}

/// The dictate key's mode. Every field is only valid in the variant that carries it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dictate {
    Idle { last_tap_release: Option<Instant> },
    Held { started: Instant, previous_tap: Option<Instant>, other_key_pressed: bool },
    HandsFree,
}

/// Pure push-to-talk / double-tap hands-free / Escape-cancel state machine.
pub struct HotkeyRecognizer {
    dictate_key: u16,
    voice_edit_key: u16,
    dictate: Dictate,
    voice_edit_held: bool,
}

impl HotkeyRecognizer {
    pub fn new(dictate_key: u16, voice_edit_key: u16) -> Self {
        Self {
            dictate_key,
            voice_edit_key,
            dictate: Dictate::Idle { last_tap_release: None },
            voice_edit_held: false,
        }
    }

    pub fn dictate_key(&self) -> u16 {
        self.dictate_key
    }

    pub fn voice_edit_key(&self) -> u16 {
        self.voice_edit_key
    }

    pub fn is_hands_free(&self) -> bool {
        matches!(self.dictate, Dictate::HandsFree)
    }

    /// Rebinding resets the latch, matching the reference app's behaviour.
    pub fn set_keys(&mut self, dictate_key: u16, voice_edit_key: u16) {
        self.dictate_key = dictate_key;
        self.voice_edit_key = voice_edit_key;
        self.dictate = Dictate::Idle { last_tap_release: None };
        self.voice_edit_held = false;
    }

    /// Forces hands-free mode on or off, for when the app stops dictation itself.
    pub fn set_hands_free(&mut self, active: bool) {
        self.dictate = if active {
            Dictate::HandsFree
        } else {
            Dictate::Idle { last_tap_release: None }
        };
    }

    pub fn step(&mut self, event: KeyEvent) -> Vec<HotkeyEvent> {
        let mut events = Vec::new();
        if event.value == VALUE_REPEAT {
            return events;
        }
        let pressed = event.value == VALUE_PRESS;

        if event.code == KEY_ESC {
            if pressed && self.is_capturing() {
                // Cancelling returns to idle without a trailing PttUp: the app aborts capture on
                // `Cancel`, so emitting an Up for the physically-held key would double-stop it.
                self.dictate = Dictate::Idle { last_tap_release: None };
                self.voice_edit_held = false;
                events.push(HotkeyEvent::Cancel);
            }
            return events;
        }

        if event.code == self.dictate_key {
            self.step_dictate(event, &mut events);
        } else if event.code == self.voice_edit_key {
            self.step_voice_edit(event, &mut events);
        } else if pressed {
            // Any other key during a hold means the user is typing a shortcut, not tapping.
            if let Dictate::Held { other_key_pressed, .. } = &mut self.dictate {
                *other_key_pressed = true;
            }
        }
        events
    }

    fn is_capturing(&self) -> bool {
        self.voice_edit_held || !matches!(self.dictate, Dictate::Idle { .. })
    }

    fn step_dictate(&mut self, event: KeyEvent, events: &mut Vec<HotkeyEvent>) {
        match self.dictate {
            Dictate::Idle { last_tap_release } => {
                if event.value == VALUE_PRESS {
                    self.dictate = Dictate::Held {
                        started: event.at,
                        previous_tap: last_tap_release,
                        other_key_pressed: false,
                    };
                    events.push(HotkeyEvent::DictatePttDown);
                }
            }
            Dictate::Held { started, previous_tap, other_key_pressed } => {
                if event.value != VALUE_RELEASE {
                    return;
                }
                let held = event.at.saturating_duration_since(started);
                let tapped = !other_key_pressed && held <= TAP_MAX;
                let double_tapped = tapped
                    && previous_tap.is_some_and(|at| event.at.saturating_duration_since(at) <= DOUBLE_TAP_GAP);
                if double_tapped {
                    // The second tap's recording stays live, so no PttUp is emitted here.
                    self.dictate = Dictate::HandsFree;
                    events.push(HotkeyEvent::DictateHandsFreeToggle);
                } else {
                    self.dictate = Dictate::Idle {
                        last_tap_release: tapped.then_some(event.at),
                    };
                    events.push(HotkeyEvent::DictatePttUp);
                }
            }
            Dictate::HandsFree => {
                if event.value == VALUE_PRESS {
                    self.dictate = Dictate::Idle { last_tap_release: None };
                    events.push(HotkeyEvent::DictateHandsFreeToggle);
                }
            }
        }
    }

    fn step_voice_edit(&mut self, event: KeyEvent, events: &mut Vec<HotkeyEvent>) {
        if event.value == VALUE_PRESS {
            // A voice-edit press during a dictate hold is a combo, not a tap.
            if let Dictate::Held { other_key_pressed, .. } = &mut self.dictate {
                *other_key_pressed = true;
            }
            if !self.voice_edit_held {
                self.voice_edit_held = true;
                events.push(HotkeyEvent::VoiceEditPttDown);
            }
        } else if event.value == VALUE_RELEASE && self.voice_edit_held {
            self.voice_edit_held = false;
            events.push(HotkeyEvent::VoiceEditPttUp);
        }
    }
}

impl Default for HotkeyRecognizer {
    fn default() -> Self {
        Self::new(DEFAULT_DICTATE_KEY, DEFAULT_VOICE_EDIT_KEY)
    }
}

/// Receives recognizer output on the listener thread.
pub type EventCallback = Arc<dyn Fn(HotkeyEvent) + Send + Sync>;

/// Watches physical keyboards on a background thread and reports recognizer events.
pub struct GlobalHotkeyListener {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

struct Shared {
    running: AtomicBool,
    dictate_key: AtomicU16,
    voice_edit_key: AtomicU16,
    hands_free: AtomicBool,
    requested_hands_free: Mutex<Option<bool>>,
}

impl Shared {
    fn new(dictate_key: u16, voice_edit_key: u16) -> Self {
        Self {
            running: AtomicBool::new(true),
            dictate_key: AtomicU16::new(dictate_key),
            voice_edit_key: AtomicU16::new(voice_edit_key),
            hands_free: AtomicBool::new(false),
            requested_hands_free: Mutex::new(None),
        }
    }
}

enum DeviceMessage {
    Key(KeyEvent),
    Detached { path: PathBuf },
}

impl GlobalHotkeyListener {
    pub fn start(dictate_key: u16, voice_edit_key: u16, on_event: EventCallback) -> Self {
        let shared = Arc::new(Shared::new(dictate_key, voice_edit_key));
        let listener_shared = shared.clone();
        let spawned = thread::Builder::new()
            .name("stepmurmur-hotkeys".to_owned())
            .spawn(move || run_listener(listener_shared, on_event));
        if let Err(error) = &spawned {
            tracing::warn!("hotkey listener thread did not start: {error}");
        }
        Self { shared, thread: spawned.ok() }
    }

    pub fn set_keys(&self, dictate_key: u16, voice_edit_key: u16) {
        self.shared.dictate_key.store(dictate_key, Ordering::SeqCst);
        self.shared.voice_edit_key.store(voice_edit_key, Ordering::SeqCst);
        self.shared.hands_free.store(false, Ordering::SeqCst);
        *lock_request(&self.shared) = Some(false);
    }

    pub fn set_hands_free_active(&self, active: bool) {
        self.shared.hands_free.store(active, Ordering::SeqCst);
        *lock_request(&self.shared) = Some(active);
    }

    pub fn is_hands_free(&self) -> bool {
        self.shared.hands_free.load(Ordering::SeqCst)
    }

    pub fn stop(&mut self) {
        self.shared.running.store(false, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for GlobalHotkeyListener {
    fn drop(&mut self) {
        self.stop();
    }
}

fn lock_request(shared: &Shared) -> std::sync::MutexGuard<'_, Option<bool>> {
    shared.requested_hands_free.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn run_listener(shared: Arc<Shared>, on_event: EventCallback) {
    let (sender, receiver) = mpsc::channel();
    let mut recognizer = HotkeyRecognizer::new(
        shared.dictate_key.load(Ordering::SeqCst),
        shared.voice_edit_key.load(Ordering::SeqCst),
    );
    let mut tracked: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut announced: Vec<String> = Vec::new();
    let mut last_scan: Option<Instant> = None;

    while shared.running.load(Ordering::SeqCst) {
        if last_scan.is_none_or(|at| at.elapsed() >= RESCAN_INTERVAL) {
            last_scan = Some(Instant::now());
            scan_keyboards(&shared, &sender, &mut tracked);
            announce(&tracked, &mut announced, &on_event);
        }

        sync_keys(&shared, &mut recognizer);
        sync_hands_free(&shared, &mut recognizer);

        match receiver.recv_timeout(DRAIN_TIMEOUT) {
            Ok(DeviceMessage::Key(event)) => {
                let events = recognizer.step(event);
                shared.hands_free.store(recognizer.is_hands_free(), Ordering::SeqCst);
                for event in events {
                    on_event(event);
                }
            }
            Ok(DeviceMessage::Detached { path }) => {
                tracked.remove(&path);
                announce(&tracked, &mut announced, &on_event);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn sync_keys(shared: &Shared, recognizer: &mut HotkeyRecognizer) {
    let dictate = shared.dictate_key.load(Ordering::SeqCst);
    let voice_edit = shared.voice_edit_key.load(Ordering::SeqCst);
    if (recognizer.dictate_key(), recognizer.voice_edit_key()) != (dictate, voice_edit) {
        recognizer.set_keys(dictate, voice_edit);
        shared.hands_free.store(false, Ordering::SeqCst);
    }
}

fn sync_hands_free(shared: &Shared, recognizer: &mut HotkeyRecognizer) {
    let requested = lock_request(shared).take();
    if let Some(active) = requested {
        recognizer.set_hands_free(active);
    }
}

fn announce(tracked: &BTreeMap<PathBuf, String>, announced: &mut Vec<String>, on_event: &EventCallback) {
    let mut names: Vec<String> = tracked.values().cloned().collect();
    names.sort();
    names.dedup();
    if names == *announced {
        return;
    }
    *announced = names.clone();
    let status = if names.is_empty() {
        "No readable keyboard devices found (check 'input' group membership).".to_owned()
    } else {
        format!("Listening on: {}", names.join(", "))
    };
    on_event(HotkeyEvent::Status(status));
}

fn scan_keyboards(shared: &Arc<Shared>, sender: &Sender<DeviceMessage>, tracked: &mut BTreeMap<PathBuf, String>) {
    let dictate = shared.dictate_key.load(Ordering::SeqCst);
    let voice_edit = shared.voice_edit_key.load(Ordering::SeqCst);

    for (path, device) in evdev::enumerate() {
        if tracked.contains_key(&path) {
            continue;
        }
        let name = device.name().unwrap_or("unknown keyboard").to_owned();
        if is_virtual_keyboard(&name) || !is_keyboard(&device, dictate, voice_edit) {
            continue;
        }
        if spawn_reader(device, path.clone(), sender.clone(), shared) {
            tracked.insert(path, name);
        }
    }
}

fn is_virtual_keyboard(name: &str) -> bool {
    // Synthetic keys from ydotool must never loop back into the recognizer.
    let name = name.to_lowercase();
    name.contains("ydotool") || name.contains("virtual")
}

fn is_keyboard(device: &Device, dictate_key: u16, voice_edit_key: u16) -> bool {
    let Some(keys) = device.supported_keys() else { return false };
    keys.contains(KeyCode::KEY_A)
        || keys.contains(KeyCode::KEY_SPACE)
        || keys.contains(KeyCode(dictate_key))
        || keys.contains(KeyCode(voice_edit_key))
}

fn spawn_reader(
    mut device: Device,
    path: PathBuf,
    sender: Sender<DeviceMessage>,
    shared: &Arc<Shared>,
) -> bool {
    let thread_name = format!("stepmurmur-keys-{}", device.name().unwrap_or("keyboard"));
    let running = shared.clone();
    thread::Builder::new()
        .name(thread_name)
        .spawn(move || read_device(&mut device, &path, &sender, &running))
        .is_ok()
}

fn read_device(device: &mut Device, path: &Path, sender: &Sender<DeviceMessage>, shared: &Arc<Shared>) {
    loop {
        if !shared.running.load(Ordering::SeqCst) {
            break;
        }
        let events: Vec<_> = match device.fetch_events() {
            Ok(events) => events.collect(),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            // The device was unplugged or the fd was revoked; the rescan re-adds it if it returns.
            Err(_) => break,
        };
        let at = Instant::now();
        for event in events {
            if event.event_type() != EventType::KEY {
                continue;
            }
            let key = KeyEvent { code: event.code(), value: event.value(), at };
            if sender.send(DeviceMessage::Key(key)).is_err() {
                return;
            }
        }
    }
    let _ = sender.send(DeviceMessage::Detached { path: path.to_path_buf() });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Instant {
        Instant::now()
    }

    fn key(code: u16, value: i32, base: Instant, millis: u64) -> KeyEvent {
        KeyEvent { code, value, at: base + Duration::from_millis(millis) }
    }

    fn press(recognizer: &mut HotkeyRecognizer, code: u16, base: Instant, millis: u64) -> Vec<HotkeyEvent> {
        recognizer.step(key(code, VALUE_PRESS, base, millis))
    }

    fn release(recognizer: &mut HotkeyRecognizer, code: u16, base: Instant, millis: u64) -> Vec<HotkeyEvent> {
        recognizer.step(key(code, VALUE_RELEASE, base, millis))
    }

    #[test]
    fn presets_round_trip_through_hotkey_name() {
        assert_eq!(hotkey_name(DEFAULT_DICTATE_KEY), "Right Alt");
        assert_eq!(hotkey_name(DEFAULT_VOICE_EDIT_KEY), "Right Ctrl");
        assert_eq!(hotkey_name(183), "F13");
        assert_eq!(hotkey_name(58), "Caps Lock");
        assert_eq!(hotkey_name(999), "Key 999");
        assert_eq!(HOTKEY_PRESETS.len(), 7);
    }

    #[test]
    fn holding_the_dictate_key_is_push_to_talk() {
        let base = base();
        let mut recognizer = HotkeyRecognizer::default();

        assert_eq!(press(&mut recognizer, DEFAULT_DICTATE_KEY, base, 0), vec![HotkeyEvent::DictatePttDown]);
        assert_eq!(release(&mut recognizer, DEFAULT_DICTATE_KEY, base, 800), vec![HotkeyEvent::DictatePttUp]);
        assert!(!recognizer.is_hands_free());

        // A long hold clears the tap latch, so the next tap cannot pair with it.
        assert_eq!(press(&mut recognizer, DEFAULT_DICTATE_KEY, base, 1_000), vec![HotkeyEvent::DictatePttDown]);
        assert_eq!(release(&mut recognizer, DEFAULT_DICTATE_KEY, base, 1_070), vec![HotkeyEvent::DictatePttUp]);
        assert!(!recognizer.is_hands_free());
    }

    #[test]
    fn double_tap_enters_hands_free_and_a_single_tap_leaves_it() {
        let base = base();
        let mut recognizer = HotkeyRecognizer::default();

        assert_eq!(press(&mut recognizer, DEFAULT_DICTATE_KEY, base, 0), vec![HotkeyEvent::DictatePttDown]);
        assert_eq!(release(&mut recognizer, DEFAULT_DICTATE_KEY, base, 80), vec![HotkeyEvent::DictatePttUp]);

        // Second tap inside both the 250 ms tap and 360 ms inter-tap windows.
        assert_eq!(
            press(&mut recognizer, DEFAULT_DICTATE_KEY, base, 300),
            vec![HotkeyEvent::DictatePttDown]
        );
        assert_eq!(
            release(&mut recognizer, DEFAULT_DICTATE_KEY, base, 380),
            vec![HotkeyEvent::DictateHandsFreeToggle]
        );
        assert!(recognizer.is_hands_free());
        assert!(recognizer.is_capturing());

        // One press while hands-free stops it, and its release is inert.
        assert_eq!(
            press(&mut recognizer, DEFAULT_DICTATE_KEY, base, 1_500),
            vec![HotkeyEvent::DictateHandsFreeToggle]
        );
        assert!(!recognizer.is_hands_free());
        assert_eq!(release(&mut recognizer, DEFAULT_DICTATE_KEY, base, 1_560), Vec::<HotkeyEvent>::new());
    }

    #[test]
    fn slow_second_tap_does_not_enter_hands_free() {
        let base = base();
        let mut recognizer = HotkeyRecognizer::default();

        assert_eq!(press(&mut recognizer, DEFAULT_DICTATE_KEY, base, 0), vec![HotkeyEvent::DictatePttDown]);
        assert_eq!(release(&mut recognizer, DEFAULT_DICTATE_KEY, base, 80), vec![HotkeyEvent::DictatePttUp]);
        // 400 ms after the first release: outside the 360 ms window.
        assert_eq!(press(&mut recognizer, DEFAULT_DICTATE_KEY, base, 480), vec![HotkeyEvent::DictatePttDown]);
        assert_eq!(release(&mut recognizer, DEFAULT_DICTATE_KEY, base, 540), vec![HotkeyEvent::DictatePttUp]);
        assert!(!recognizer.is_hands_free());
    }

    #[test]
    fn a_combo_during_the_hold_does_not_arm_the_double_tap() {
        let base = base();
        let mut recognizer = HotkeyRecognizer::default();

        assert_eq!(press(&mut recognizer, DEFAULT_DICTATE_KEY, base, 0), vec![HotkeyEvent::DictatePttDown]);
        assert_eq!(press(&mut recognizer, KeyCode::KEY_C.0, base, 40), Vec::<HotkeyEvent>::new());
        assert_eq!(release(&mut recognizer, KeyCode::KEY_C.0, base, 60), Vec::<HotkeyEvent>::new());
        assert_eq!(release(&mut recognizer, DEFAULT_DICTATE_KEY, base, 100), vec![HotkeyEvent::DictatePttUp]);
        assert!(!recognizer.is_hands_free());

        // The suppressed tap must not arm a second one either.
        assert_eq!(press(&mut recognizer, DEFAULT_DICTATE_KEY, base, 150), vec![HotkeyEvent::DictatePttDown]);
        assert_eq!(release(&mut recognizer, DEFAULT_DICTATE_KEY, base, 200), vec![HotkeyEvent::DictatePttUp]);
        assert!(!recognizer.is_hands_free());
    }

    #[test]
    fn escape_cancels_push_to_talk_and_hands_free() {
        let base = base();
        let mut recognizer = HotkeyRecognizer::default();

        assert_eq!(press(&mut recognizer, DEFAULT_DICTATE_KEY, base, 0), vec![HotkeyEvent::DictatePttDown]);
        assert_eq!(press(&mut recognizer, KEY_ESC, base, 100), vec![HotkeyEvent::Cancel]);
        // The physical release after a cancel is inert.
        assert_eq!(release(&mut recognizer, DEFAULT_DICTATE_KEY, base, 200), Vec::<HotkeyEvent>::new());

        // A second tap immediately after a cancel must not pair with the cancelled press.
        assert_eq!(press(&mut recognizer, DEFAULT_DICTATE_KEY, base, 300), vec![HotkeyEvent::DictatePttDown]);
        assert_eq!(release(&mut recognizer, DEFAULT_DICTATE_KEY, base, 350), vec![HotkeyEvent::DictatePttUp]);
        assert!(!recognizer.is_hands_free());

        recognizer.set_hands_free(true);
        assert_eq!(press(&mut recognizer, KEY_ESC, base, 1_000), vec![HotkeyEvent::Cancel]);
        assert!(!recognizer.is_hands_free());

        // Escape while idle is not a cancel.
        assert_eq!(press(&mut recognizer, KEY_ESC, base, 2_000), Vec::<HotkeyEvent>::new());
    }

    #[test]
    fn voice_edit_is_its_own_push_to_talk() {
        let base = base();
        let mut recognizer = HotkeyRecognizer::default();

        assert_eq!(press(&mut recognizer, DEFAULT_VOICE_EDIT_KEY, base, 0), vec![HotkeyEvent::VoiceEditPttDown]);
        assert_eq!(
            recognizer.step(key(DEFAULT_VOICE_EDIT_KEY, VALUE_REPEAT, base, 30)),
            Vec::<HotkeyEvent>::new()
        );
        assert_eq!(release(&mut recognizer, DEFAULT_VOICE_EDIT_KEY, base, 200), vec![HotkeyEvent::VoiceEditPttUp]);
        assert_eq!(release(&mut recognizer, DEFAULT_VOICE_EDIT_KEY, base, 400), Vec::<HotkeyEvent>::new());
    }

    #[test]
    fn autorepeat_never_moves_the_state_machine() {
        let base = base();
        let mut recognizer = HotkeyRecognizer::default();

        assert_eq!(
            recognizer.step(key(DEFAULT_DICTATE_KEY, VALUE_PRESS, base, 0)),
            vec![HotkeyEvent::DictatePttDown]
        );
        assert_eq!(
            recognizer.step(key(DEFAULT_DICTATE_KEY, VALUE_REPEAT, base, 20)),
            Vec::<HotkeyEvent>::new()
        );
        assert_eq!(
            recognizer.step(key(DEFAULT_DICTATE_KEY, VALUE_RELEASE, base, 40)),
            vec![HotkeyEvent::DictatePttUp]
        );
    }

    #[test]
    fn rebinding_resets_the_latch() {
        let base = base();
        let mut recognizer = HotkeyRecognizer::default();
        recognizer.set_hands_free(true);

        recognizer.set_keys(KEY_ESC + 100, DEFAULT_VOICE_EDIT_KEY);
        assert!(!recognizer.is_hands_free());
        assert_eq!(press(&mut recognizer, DEFAULT_DICTATE_KEY, base, 0), Vec::<HotkeyEvent>::new());
        assert_eq!(
            press(&mut recognizer, KEY_ESC + 100, base, 10),
            vec![HotkeyEvent::DictatePttDown]
        );
    }

    #[test]
    fn virtual_keyboards_are_ignored() {
        assert!(is_virtual_keyboard("ydotool virtual keyboard"));
        assert!(is_virtual_keyboard("VirtualBox USB Tablet"));
        assert!(!is_virtual_keyboard("AT Translated Set 2 keyboard"));
        assert!(!is_virtual_keyboard("Logitech MX Keys"));
    }
}
