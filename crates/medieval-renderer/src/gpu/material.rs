//! World material IDs: what `fs_box` and `fs_puff` in `effects.wgsl` paint on a world instance.
//! The shader declares the same names and numbers.

macro_rules! materials {
    ($($(#[$attribute:meta])* $name:ident = $id:literal;)*) => {
        $($(#[$attribute])* pub(crate) const $name: f32 = $id;)*

        #[cfg(test)]
        const ALL: &[(&str, f32)] = &[$((stringify!($name), $id)),*];
    };
}

materials! {
    RAIN_MATERIAL = 0.0;
    ARROW_MATERIAL = 1.0;
    RUBBLE_MATERIAL = 2.0;
    SPLINTER_MATERIAL = 3.0;
    /// From here up: soft puffs that face the camera, not boxes.
    DUST_MATERIAL = 4.0;
    SMOKE_MATERIAL = 5.0;
    SPARK_MATERIAL = 6.0;
}

/// Whether instances of `material` are puffs.
pub(crate) fn is_puff(material: f32) -> bool {
    material >= DUST_MATERIAL
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shader_declares_the_same_materials() {
        let declared: Vec<_> = super::super::EFFECTS_SHADER
            .lines()
            .filter(|line| line.starts_with("const ") && line.contains("_MATERIAL"))
            .map(str::to_owned)
            .collect();
        let expected: Vec<_> = ALL
            .iter()
            .map(|(name, id)| format!("const {name}: f32 = {id:?};"))
            .collect();
        assert_eq!(declared, expected);
    }
}
