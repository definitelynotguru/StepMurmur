//! The StepFun Rainbrand visual system: Paper Light and Night Dark palettes, the `rune-kit`
//! tokens derived from them, type styles, brand marks and the monochrome icon set.

use rune::image::{downsample_rgba, png_rgba_bytes};
use rune::tok::Family;
use rune::theme::srgb_decode;
use rune::{Color, Icon, Shadow, TextStyle, TrayIcon};
use rune_kit::{
    BySize, ButtonMetrics, FieldMetrics, IconButtonMetrics, Kit, KeybindMetrics, PaletteFocus, PaletteSeed, Radius,
    SegmentedMetrics, StateColors, SwitchLook,
};

/// Opaque sRGB `0xRRGGBB`.
fn rgb(hex: u32) -> Color {
    rgba(hex, 1.0)
}

/// sRGB `0xRRGGBB` at straight alpha `a`.
fn rgba(hex: u32, a: f32) -> Color {
    let channel = |shift: u32| srgb_decode(((hex >> shift) & 0xFF) as f32 / 255.0);
    Color { r: channel(16), g: channel(8), b: channel(0), a }
}

/// Every colour the app paints, for one appearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepPalette {
    pub dark: bool,
    /// The window ground behind every page.
    pub canvas: Color,
    /// The sidebar and section ground.
    pub paper: Color,
    /// Cards and fields.
    pub surface: Color,
    /// Panels raised above a card (popups, hovered rows).
    pub surface_raised: Color,
    /// Inset wells: code, output and switch tracks.
    pub inset: Color,
    /// The 1 px hairline of cards, fields and dividers.
    pub border: Color,
    pub border_hover: Color,
    /// The ring of a selected segment or an active card.
    pub border_strong: Color,
    pub ink: Color,
    pub ink_secondary: Color,
    pub ink_tertiary: Color,
    pub primary_btn_bg: Color,
    pub primary_btn_fg: Color,
    /// Active dots, waveform bars, active tabs and radios, links and focus outlines only.
    pub signal_blue: Color,
    pub signal_blue_deep: Color,
    /// Small badges and markers only, never body text.
    pub maker_yellow: Color,
    /// The secondary panel: segmented grooves, chips and metric strips.
    pub cloud_mist: Color,
    pub danger: Color,
    pub success: Color,
    /// `#1A1A1A` in both appearances: the ink on Maker Yellow badges and the pill's ground.
    pub ink_black: Color,
    /// The floating pill, the same Ink Black in both appearances so it reads over any window.
    pub pill_fill: Color,
    pub pill_border: Color,
}

impl StepPalette {
    /// Paper Light.
    pub fn light() -> StepPalette {
        StepPalette {
            dark: false,
            canvas: rgb(0xF8F8F6),
            paper: rgb(0xF7F7F5),
            surface: rgb(0xFFFFFF),
            surface_raised: rgb(0xFFFFFF),
            inset: rgb(0xE6E8EC),
            border: rgb(0xDDDDD9),
            border_hover: rgb(0xC9C9C4),
            border_strong: rgb(0xB8B8B3),
            ink: rgb(0x1A1A1A),
            ink_secondary: rgba(0x000000, 0.64),
            ink_tertiary: rgba(0x000000, 0.48),
            primary_btn_bg: rgb(0x1A1A1A),
            primary_btn_fg: rgb(0xFFFFFF),
            cloud_mist: rgb(0xF2F3F5),
            ..StepPalette::accents(false)
        }
    }

    /// Night Dark, the Open Platform dark UI.
    pub fn dark() -> StepPalette {
        StepPalette {
            dark: true,
            canvas: rgb(0x17171A),
            paper: rgb(0x1C1C1F),
            surface: rgb(0x232324),
            surface_raised: rgb(0x2A2A2B),
            inset: rgb(0x1D1D20),
            border: rgb(0x38393D),
            border_hover: rgb(0x555659),
            border_strong: rgb(0x606163),
            ink: rgba(0xFFFFFF, 0.88),
            ink_secondary: rgba(0xFFFFFF, 0.64),
            ink_tertiary: rgba(0xFFFFFF, 0.48),
            primary_btn_bg: rgb(0xFFFFFF),
            primary_btn_fg: rgb(0x1A1A1A),
            cloud_mist: rgb(0x2A2A2B),
            ..StepPalette::accents(true)
        }
    }

    pub fn for_mode(dark: bool) -> StepPalette {
        if dark { StepPalette::dark() } else { StepPalette::light() }
    }

    /// The colours both appearances share; the neutral fields are overwritten by the caller.
    fn accents(dark: bool) -> StepPalette {
        let unset = Color::TRANSPARENT;
        StepPalette {
            dark,
            canvas: unset,
            paper: unset,
            surface: unset,
            surface_raised: unset,
            inset: unset,
            border: unset,
            border_hover: unset,
            border_strong: unset,
            ink: unset,
            ink_secondary: unset,
            ink_tertiary: unset,
            primary_btn_bg: unset,
            primary_btn_fg: unset,
            cloud_mist: unset,
            signal_blue: rgb(0x00A9FF),
            signal_blue_deep: rgb(0x008DD6),
            maker_yellow: rgb(0xF9B845),
            danger: rgb(0xE5484D),
            success: rgb(0x18A957),
            ink_black: rgb(0x1A1A1A),
            pill_fill: rgba(0x1A1A1A, 0.96),
            pill_border: rgb(0x38393D),
        }
    }

    /// Link and accent text: the deep blue on paper, where the bright one lacks contrast.
    pub fn link(&self) -> Color {
        if self.dark { self.signal_blue } else { self.signal_blue_deep }
    }

    /// A hover wash over any ground of this appearance.
    pub fn hover(&self) -> Color {
        if self.dark { rgba(0xFFFFFF, 0.05) } else { rgba(0x000000, 0.035) }
    }

    pub fn pressed(&self) -> Color {
        if self.dark { rgba(0xFFFFFF, 0.09) } else { rgba(0x000000, 0.06) }
    }

    /// The soft Gaussian under cards that float (popups, the pill).
    pub fn float_shadow(&self) -> Shadow {
        Shadow { y: 8.0, blur: 28.0, color: Color::BLACK.alpha(if self.dark { 0.45 } else { 0.10 }), ..Shadow::default() }
    }
}

fn ring(color: Color) -> Shadow {
    Shadow { spread: 1.0, color, ..Shadow::default() }
}

fn drop(y: f32, blur: f32, color: Color) -> Shadow {
    Shadow { y, blur, color, ..Shadow::default() }
}

/// Status tokens as tints of the status colour, so one token sits on cards and canvas alike.
fn state(color: Color) -> StateColors {
    StateColors { bg: color.alpha(0.12), fg: color, border: color.alpha(0.36), icon: color }
}

/// The `rune-kit` theme: every kit control (buttons, switches, fields, segmented controls,
/// selects, badges, dividers, keycaps) drawn in Rainbrand tokens.
pub fn step_kit(dark: bool) -> Kit {
    let p = StepPalette::for_mode(dark);
    let seed_fg = if dark { Color::WHITE } else { p.ink };
    let mut k = Kit::from_palette_focus(
        PaletteSeed { bg: p.surface, fg: seed_fg, accent: p.signal_blue },
        PaletteFocus::Custom(p.signal_blue),
    );
    let white = Color::WHITE;
    let c = &mut k.c;
    c.page = p.canvas;
    c.bg_base = p.surface;
    c.bg_deep = p.canvas;
    c.layer_01 = p.cloud_mist;
    c.layer_02 = p.cloud_mist;
    c.layer_03 = p.inset;
    c.layer_04 = if dark { p.border } else { p.inset };
    c.bg_button_neutral = p.surface;
    c.bg_inverse = p.primary_btn_bg;
    c.bg_contrast = p.primary_btn_bg;
    c.bg_icon_button_contrast = p.primary_btn_bg;
    c.bg_accent = p.signal_blue;
    c.submit_highlight = Color::TRANSPARENT;
    c.submit_hover = if dark { Color::BLACK.alpha(0.08) } else { white.alpha(0.12) };
    c.submit_fg = p.primary_btn_fg;
    c.submit_icon = p.primary_btn_fg;
    c.contrast_hover = c.submit_hover;
    c.contrast_pressed = if dark { Color::BLACK.alpha(0.14) } else { white.alpha(0.2) };
    c.text_base = p.ink;
    c.text_muted = p.ink_secondary;
    c.text_faint = p.ink_tertiary;
    c.text_inverse = p.primary_btn_fg;
    c.text_contrast = p.primary_btn_fg;
    c.text_accent = p.link();
    c.icon_base = p.ink;
    c.icon_muted = p.ink_secondary;
    c.icon_faint = p.ink_tertiary;
    c.icon_inverse = p.primary_btn_fg;
    c.icon_contrast = p.primary_btn_fg;
    c.icon_accent = p.signal_blue;
    c.border_muted = p.border;
    c.border_base = p.border;
    c.border_strong = p.border_strong;
    c.border_focus = p.signal_blue;
    c.border_hover = p.border_hover;
    c.border_weak = p.border;
    c.std_border = p.border;
    c.hover = p.hover();
    c.pressed = p.pressed();
    c.knob = white;
    c.knob_on = white;
    c.surface_raised = p.surface_raised;
    c.surface_raised_base = p.surface_raised;
    c.success = state(p.success);
    c.warning = state(p.maker_yellow);
    c.danger = state(p.danger);
    c.info = state(p.signal_blue);

    let shadow = Color::BLACK.alpha(if dark { 0.40 } else { 0.08 });
    let e = &mut k.elevation;
    e.raised = vec![drop(1.0, 2.0, shadow), ring(p.border)];
    e.floating = vec![p.float_shadow(), ring(p.border)];
    e.overlay = vec![p.float_shadow(), ring(p.border)];
    e.md = vec![p.float_shadow()];
    e.button_neutral = vec![ring(p.border)];
    e.button_contrast = Vec::new();
    e.elements = vec![drop(0.5, 1.5, Color::BLACK.alpha(0.18))];
    e.switch_off = Vec::new();
    e.switch_on = Vec::new();
    k.elevation = std::mem::take(&mut k.elevation).with_input(vec![ring(p.border)]);

    k.radius = Radius { xs: 3.0, sm: 4.0, md: 6.0, lg: 8.0, xl: 8.0 };
    let button = |height, padding_x, radius| ButtonMetrics { height, padding_x, radius, icon: 15.0 };
    k.metrics.button = Some(BySize {
        mini: button(20.0, 8.0, 4.0),
        small: button(24.0, 10.0, 6.0),
        regular: button(30.0, 12.0, 6.0),
        large: button(34.0, 14.0, 8.0),
        extra_large: button(40.0, 18.0, 8.0),
    });
    let square = |size, radius, icon| IconButtonMetrics { size, radius, icon };
    k.metrics.icon_button = Some(BySize {
        mini: square(20.0, 4.0, 12.0),
        small: square(24.0, 6.0, 14.0),
        regular: square(30.0, 6.0, 16.0),
        large: square(34.0, 8.0, 16.0),
        extra_large: square(40.0, 8.0, 18.0),
    });
    k.metrics.field = Some(FieldMetrics {
        height: 32.0,
        large_height: 36.0,
        padding_x: 10.0,
        radius: 6.0,
        focus_width: 1.5,
        focus_offset: -1.0,
    });
    k.metrics.segmented = Some(SegmentedMetrics { height: 30.0, padding_x: 10.0, radius: 7.0, inset: 2.0, gap: 2.0 });
    k.metrics.switch_look = Some(SwitchLook::flat(&k));
    k.metrics.keybind = Some(KeybindMetrics {
        height: 18.0,
        padding_x: 5.0,
        radius: 4.0,
        border_width: 1.0,
        border_color: p.border,
        label: ty::MONO_SMALL,
    });
    k.metrics.divider_thickness = Some(1.0);
    k
}

/// Type styles. Display headings and model titles set in Lora (falling back to the sans slot
/// where it isn't installed), UI copy and numerals in Inter, hotkeys, timestamps, token counts
/// and endpoint paths in the monospace slot.
pub mod ty {
    use super::{Family, TextStyle};

    const SERIF: Family = Family::Named("Lora");

    pub const DISPLAY: TextStyle = TextStyle::new(26.0, 500.0).family(SERIF).lh(32.0).tracking(-0.3);
    pub const TITLE: TextStyle = TextStyle::new(17.0, 500.0).family(SERIF).lh(24.0);
    pub const BRAND: TextStyle = TextStyle::new(15.0, 600.0).family(SERIF).lh(20.0);
    pub const HEADING: TextStyle = TextStyle::new(14.0, 600.0).lh(20.0);
    pub const BODY: TextStyle = TextStyle::new(13.0, 400.0).lh(20.0);
    pub const BODY_LARGE: TextStyle = TextStyle::new(14.0, 400.0).lh(22.0);
    pub const LABEL: TextStyle = TextStyle::new(13.0, 500.0).lh(18.0);
    pub const CAPTION: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
    pub const EYEBROW: TextStyle = TextStyle::new(10.5, 600.0).mono().lh(14.0).tracking(0.6);
    pub const MONO: TextStyle = TextStyle::new(12.0, 400.0).mono().lh(16.0);
    pub const MONO_SMALL: TextStyle = TextStyle::new(10.5, 500.0).mono().lh(12.0);
    pub const METRIC: TextStyle = TextStyle::new(22.0, 500.0).mono().lh(28.0);
    pub const TAG: TextStyle = TextStyle::new(10.0, 700.0).lh(12.0).tracking(0.5);
}

/// The brand marks, embedded so the binary carries them.
pub mod brand {
    /// The black Step mark for light grounds, 512 × 512.
    pub const MARK_DARK_PNG: &[u8] = include_bytes!("../../../assets/brand/step-mark-dark.png");
    /// The white Step mark for dark grounds and the Ink Black pill, 512 × 512.
    pub const MARK_LIGHT_PNG: &[u8] = include_bytes!("../../../assets/brand/step-mark-light.png");
    /// The black StepFun lockup for light grounds, 1920 × 512.
    pub const LOCKUP_DARK_PNG: &[u8] = include_bytes!("../../../assets/brand/stepfun-lockup-dark.png");
    /// The white StepFun lockup for dark grounds, 1920 × 512.
    pub const LOCKUP_LIGHT_PNG: &[u8] = include_bytes!("../../../assets/brand/stepfun-lockup-light.png");
}

/// The Step mark as a system tray icon, `px` square: white for dark panels, black for light.
pub fn tray_icon(px: u32, dark_panel: bool) -> TrayIcon {
    let png = if dark_panel { brand::MARK_LIGHT_PNG } else { brand::MARK_DARK_PNG };
    let (w, h, rgba) = png_rgba_bytes(png).expect("embedded Step mark is a valid PNG");
    let (w, h, rgba) = downsample_rgba(w, h, rgba, px, px).expect("Step mark downsamples");
    TrayIcon::rgba(w, h, rgba)
}

/// Monochrome icons, drawn in their element's colour. Strokes sit on a 24 point grid.
pub mod icons {
    use super::Icon;

    macro_rules! stroke {
        ($name:ident, $id:literal, $body:literal) => {
            pub static $name: Icon = Icon {
                name: $id,
                view: 24.0,
                body: concat!(
                    r#"<g fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">"#,
                    $body,
                    "</g>"
                ),
            };
        };
    }

    /// The five-square Step staircase cut out of a disc, as `step-mark-*.png` draws it.
    pub static STEP_MARK: Icon = Icon {
        name: "step-mark",
        view: 512.0,
        body: r#"<path fill="currentColor" fill-rule="evenodd" d="M256 0A256 256 0 1 1 256 512A256 256 0 1 1 256 0ZM208 93H302V186H208ZM324 93H418V186H324ZM208 208H302V301H208ZM93 324H186V417H93ZM208 324H302V417H208Z"/>"#,
    };

    stroke!(MIC, "mic", r#"<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0"/><path d="M12 18v3"/>"#);
    pub static STOP: Icon = Icon {
        name: "stop",
        view: 24.0,
        body: r#"<rect x="6.5" y="6.5" width="11" height="11" rx="2.5" fill="currentColor"/>"#,
    };
    stroke!(COPY, "copy", r#"<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V6a2 2 0 0 1 2-2h8"/>"#);
    stroke!(CHECK, "check", r#"<path d="M5 12.5l4.5 4.5L19 7.5"/>"#);
    stroke!(
        PASTE,
        "paste",
        r#"<rect x="6" y="4.5" width="12" height="16" rx="2"/><path d="M9.5 3h5v3h-5z"/><path d="M9.5 12h5M9.5 15.5h3"/>"#
    );
    stroke!(
        TRASH,
        "trash",
        r#"<path d="M4.5 7h15"/><path d="M9.5 7V4.5h5V7"/><path d="M6.5 7l1 13h9l1-13"/><path d="M10.5 11v5.5M13.5 11v5.5"/>"#
    );
    stroke!(
        SPARKLES,
        "sparkles",
        r#"<path d="M11 3.5l1.6 4.4 4.4 1.6-4.4 1.6L11 15.5l-1.6-4.4L5 9.5l4.4-1.6z"/><path d="M18 14l.8 2.2L21 17l-2.2.8L18 20l-.8-2.2L15 17l2.2-.8z"/>"#
    );
    stroke!(
        SETTINGS,
        "settings",
        r#"<circle cx="12" cy="12" r="3"/><path d="M12 2.8v2.4M12 18.8v2.4M2.8 12h2.4M18.8 12h2.4M5.5 5.5l1.7 1.7M16.8 16.8l1.7 1.7M5.5 18.5l1.7-1.7M16.8 7.2l1.7-1.7"/>"#
    );
    stroke!(
        BOOK,
        "book",
        r#"<path d="M5 4.5A1.5 1.5 0 0 1 6.5 3H19v15H6.5A1.5 1.5 0 0 0 5 19.5z"/><path d="M5 19.5A1.5 1.5 0 0 0 6.5 21H19v-3"/><path d="M9 7.5h6"/>"#
    );
    stroke!(
        SLIDERS,
        "sliders",
        r#"<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="17" r="2"/>"#
    );
    stroke!(CLOCK, "clock", r#"<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>"#);
    stroke!(X, "x", r#"<path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/>"#);
    stroke!(ARROW_UP_RIGHT, "arrow-up-right", r#"<path d="M7.5 16.5l9-9"/><path d="M9 7.5h7.5V15"/>"#);
    stroke!(PLUS, "plus", r#"<path d="M12 5.5v13M5.5 12h13"/>"#);
    stroke!(SEARCH, "search", r#"<circle cx="11" cy="11" r="6.5"/><path d="M16 16l4 4"/>"#);
    stroke!(ALERT, "alert", r#"<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5v5.5"/><path d="M12 16.3v.2"/>"#);
    stroke!(KEY, "key", r#"<circle cx="8" cy="15" r="4"/><path d="M11 12l8-8M16 7l2 2"/>"#);
}
