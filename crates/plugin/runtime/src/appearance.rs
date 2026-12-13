//! The window backdrop a plugin can ask for with `appearance.set-backdrop`.

/// The OS material behind Hexa's windows, as named in the WIT and in the
/// `window.backdrop` setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    #[default]
    Opaque,
    Transparent,
    Blurred,
    Mica,
    MicaAlt,
}

/// The lowest opacity a plugin can set: below it, text over the desktop
/// stops being readable.
pub const MIN_OPACITY: f32 = 0.5;

/// `opacity` from a plugin, raised to [`MIN_OPACITY`]; an error for NaN or a
/// value outside 0.0 to 1.0.
pub fn plugin_opacity(opacity: f32) -> Result<f32, String> {
    if !(0.0..=1.0).contains(&opacity) {
        return Err(format!("opacity must be from 0.0 to 1.0, not {opacity}"));
    }
    Ok(opacity.max(MIN_OPACITY))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opacity_is_raised_and_checked() {
        assert_eq!(plugin_opacity(0.2), Ok(0.5));
        assert_eq!(plugin_opacity(0.8), Ok(0.8));
        assert_eq!(plugin_opacity(1.0), Ok(1.0));
        assert!(plugin_opacity(f32::NAN).is_err());
        assert!(plugin_opacity(1.01).is_err());
    }
}
