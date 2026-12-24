use ab_glyph::FontArc;
use std::sync::OnceLock;
use tc_core::project::FontFamily;

static SANS_BYTES: &[u8] = include_bytes!("../assets/fonts/sans_bold.ttf");
static SERIF_BYTES: &[u8] = include_bytes!("../assets/fonts/serif_bold.ttf");
static CONDENSED_BYTES: &[u8] = include_bytes!("../assets/fonts/condensed_bold.ttf");
static MONO_BYTES: &[u8] = include_bytes!("../assets/fonts/mono_bold.ttf");

/// Returns a bundled SIL OFL static Bold font face with zero OS font dependency.
pub fn bundled_font(family: FontFamily) -> &'static FontArc {
    static SANS: OnceLock<FontArc> = OnceLock::new();
    static SERIF: OnceLock<FontArc> = OnceLock::new();
    static CONDENSED: OnceLock<FontArc> = OnceLock::new();
    static MONO: OnceLock<FontArc> = OnceLock::new();

    match family {
        FontFamily::Sans => SANS.get_or_init(|| {
            FontArc::try_from_slice(SANS_BYTES).expect("bundled sans_bold.ttf must be valid")
        }),
        FontFamily::Serif => SERIF.get_or_init(|| {
            FontArc::try_from_slice(SERIF_BYTES).expect("bundled serif_bold.ttf must be valid")
        }),
        FontFamily::Condensed => CONDENSED.get_or_init(|| {
            FontArc::try_from_slice(CONDENSED_BYTES)
                .expect("bundled condensed_bold.ttf must be valid")
        }),
        FontFamily::Mono => MONO.get_or_init(|| {
            FontArc::try_from_slice(MONO_BYTES).expect("bundled mono_bold.ttf must be valid")
        }),
    }
}
