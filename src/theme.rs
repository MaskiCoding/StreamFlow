use rune::{Color, Shadow};
use rune_kit::{Kit, PaletteFocus, PaletteSeed, StateColors};

const CANVAS: u32 = 0x00f4_ecf1;
const TEXT: u32 = 0x002a_1d2e;
const MUTED: u32 = 0x006b_6070;
const ACCENT: u32 = 0x007a_5fd0;
const ACCENT_FG: u32 = 0x00fd_fbfd;
const BORDER: u32 = 0x00dd_d0d9;
const INPUT_BORDER: u32 = 0x00d0_c1cb;
const RAISED: u32 = 0x00ed_e3ea;
const SURFACE_HOVER: u32 = 0x00e5_d9e2;
const ERROR: u32 = 0x00d2_2f63;
const ERROR_SURFACE: u32 = 0x00fb_e9ef;
const ACCENT_SURFACE: u32 = 0x00e4_daf5;
const WARNING: u32 = 0x00c9_8a1a;
const WARNING_SURFACE: u32 = 0x00fb_f2df;
const ONLINE: u32 = 0x002a_8a56;
const ONLINE_SURFACE: u32 = 0x00e5_f4ec;

pub fn streamflow_kit() -> Kit {
    let canvas = Color::srgb(CANVAS);
    let text = Color::srgb(TEXT);
    let accent = Color::srgb(ACCENT);
    let border = Color::srgb(BORDER);
    let input_border = Color::srgb(INPUT_BORDER);

    let mut kit = Kit::from_palette_focus(
        PaletteSeed {
            bg: canvas,
            fg: text,
            accent,
        },
        PaletteFocus::Accent,
    );

    apply_palette(&mut kit, canvas, text, accent, border);
    kit = apply_elevation(kit, border, input_border);

    kit.with_fill_fields(true)
}

fn apply_palette(kit: &mut Kit, canvas: Color, text: Color, accent: Color, border: Color) {
    let muted = Color::srgb(MUTED);
    let accent_fg = Color::srgb(ACCENT_FG);
    let raised = Color::srgb(RAISED);
    let error = Color::srgb(ERROR);

    kit.c.page = canvas;
    kit.c.bg_base = canvas;
    kit.c.bg_deep = canvas;
    kit.c.layer_01 = raised;
    kit.c.bg_button_neutral = raised;
    kit.c.surface_raised = raised;
    kit.c.surface_raised_base = raised;
    kit.c.surface_weak = raised;
    kit.c.surface_hover = Color::srgb(SURFACE_HOVER);

    kit.c.text_base = text;
    kit.c.text_strong = text;
    kit.c.std_text = text;
    kit.c.icon_base = text;
    kit.c.std_icon_strong = text;
    kit.c.text_muted = muted;
    kit.c.text_weak = muted;
    kit.c.icon_muted = muted;
    kit.c.std_icon = muted;

    kit.c.bg_accent = accent;
    kit.c.text_accent = accent;
    kit.c.icon_accent = accent;
    kit.c.border_focus = accent;
    kit.c.border_active = accent;
    kit.c.bg_contrast = accent;
    kit.c.bg_icon_button_contrast = accent;
    kit.c.text_contrast = accent_fg;
    kit.c.icon_contrast = accent_fg;
    kit.c.submit_fg = accent_fg;
    kit.c.submit_icon = accent_fg;

    kit.c.border_base = border;
    kit.c.border_muted = border;
    kit.c.border_weak = border;
    kit.c.std_border = border;

    kit.c.danger = StateColors {
        bg: Color::srgb(ERROR_SURFACE),
        fg: error,
        border: error,
        icon: error,
    };
    kit.c.info = StateColors {
        bg: Color::srgb(ACCENT_SURFACE),
        fg: accent,
        border: accent,
        icon: accent,
    };
    let warning = Color::srgb(WARNING);
    kit.c.warning = StateColors {
        bg: Color::srgb(WARNING_SURFACE),
        fg: warning,
        border: warning,
        icon: warning,
    };
    let online = Color::srgb(ONLINE);
    kit.c.success = StateColors {
        bg: Color::srgb(ONLINE_SURFACE),
        fg: online,
        border: online,
        icon: online,
    };
}

fn apply_elevation(mut kit: Kit, border: Color, input_border: Color) -> Kit {
    for list in [
        &mut kit.elevation.raised,
        &mut kit.elevation.floating,
        &mut kit.elevation.overlay,
        &mut kit.elevation.button_neutral,
        &mut kit.elevation.button_contrast,
        &mut kit.elevation.elements,
        &mut kit.elevation.md,
    ] {
        for shadow in list.iter_mut() {
            if shadow.blur == 0.0 {
                shadow.color = border;
            }
        }
    }

    kit.ring = None;
    kit.elevation = kit.elevation.with_input(vec![Shadow {
        spread: 1.0,
        inset: true,
        color: input_border,
        ..Shadow::default()
    }]);
    kit
}
