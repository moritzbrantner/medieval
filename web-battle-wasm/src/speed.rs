//! How much simulation a frame may run.

/// Tick budget per frame at 1×; the scheduler scales it with the simulation
/// speed so a fast speed is not silently capped back towards 1×.
const MAX_TICKS_PER_FRAME: u32 = 5;

/// Documented single-player simulation speeds. Speed (like pause) only changes
/// how many fixed ticks the frame scheduler runs for a span of wall time; every
/// tick still runs the same core rules, so simulation truth at a tick is the
/// same at every speed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SimulationSpeed {
    Half,
    #[default]
    Normal,
    Double,
    Quadruple,
}

impl SimulationSpeed {
    pub(crate) const ALL: [Self; 4] = [Self::Half, Self::Normal, Self::Double, Self::Quadruple];

    pub(crate) const fn multiplier(self) -> f64 {
        match self {
            Self::Half => 0.5,
            Self::Normal => 1.0,
            Self::Double => 2.0,
            Self::Quadruple => 4.0,
        }
    }

    pub(crate) fn from_multiplier(multiplier: f64) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|speed| speed.multiplier() == multiplier)
            .ok_or_else(|| format!("unsupported simulation speed {multiplier}; use 0.5, 1, 2 or 4"))
    }

    /// Ticks the scheduler may run in one frame at this speed.
    pub(crate) fn max_ticks_per_frame(self) -> u32 {
        (f64::from(MAX_TICKS_PER_FRAME) * self.multiplier()).ceil() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_documented_simulation_speeds_are_accepted() {
        for (multiplier, speed) in [
            (0.5, SimulationSpeed::Half),
            (1.0, SimulationSpeed::Normal),
            (2.0, SimulationSpeed::Double),
            (4.0, SimulationSpeed::Quadruple),
        ] {
            assert_eq!(SimulationSpeed::from_multiplier(multiplier), Ok(speed));
        }
        for multiplier in [0.0, 3.0, 8.0, f64::NAN, -1.0] {
            assert!(SimulationSpeed::from_multiplier(multiplier).is_err());
        }
        assert_eq!(SimulationSpeed::default().multiplier(), 1.0);
        assert_eq!(SimulationSpeed::Quadruple.max_ticks_per_frame(), 20);
        assert_eq!(SimulationSpeed::Half.max_ticks_per_frame(), 3);
    }
}
