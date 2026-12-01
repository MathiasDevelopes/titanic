/// Playback volume in percent of the original, 0–200.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Volume(u8);

impl Volume {
    pub(crate) const MAX_PERCENT: u8 = 200;
    pub(crate) const NORMAL: Self = Self(100);

    pub(crate) fn from_percent(percent: i64) -> Option<Self> {
        u8::try_from(percent)
            .ok()
            .filter(|p| *p <= Self::MAX_PERCENT)
            .map(Self)
    }

    pub(crate) fn percent(self) -> u8 {
        self.0
    }

    pub(crate) fn gain(self) -> f32 {
        f32::from(self.0) / 100.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_zero_to_two_hundred_percent() {
        assert_eq!(Volume::from_percent(0).map(Volume::percent), Some(0));
        assert_eq!(Volume::from_percent(200).map(Volume::percent), Some(200));
        assert_eq!(Volume::from_percent(201), None);
        assert_eq!(Volume::from_percent(-1), None);
    }

    #[test]
    fn normal_volume_is_unity_gain() {
        assert!((Volume::NORMAL.gain() - 1.0).abs() < f32::EPSILON);
    }
}
