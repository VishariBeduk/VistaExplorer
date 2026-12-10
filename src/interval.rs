//! Port of `StartVista.Model.TimerInterval`: the slide show speed.

use std::fmt;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimerInterval {
    seconds: u32,
    /// 0, or one of 1 | 10 | 100 | 500 | 750 while `seconds == 0`.
    milliseconds: u32,
}

impl TimerInterval {
    pub fn new(seconds: u32) -> Self {
        TimerInterval { seconds, milliseconds: 0 }
    }

    pub fn get(&self) -> Duration {
        Duration::from_secs(self.seconds as u64) + Duration::from_millis(self.milliseconds as u64)
    }

    pub fn slower(&mut self) {
        if self.seconds > 0 {
            self.seconds += 1;
        } else {
            match self.milliseconds {
                1 => self.milliseconds = 10,
                10 => self.milliseconds = 100,
                100 => self.milliseconds = 500,
                500 => self.milliseconds = 750,
                750 => {
                    self.milliseconds = 0;
                    self.seconds = 1;
                }
                _ => {}
            }
        }
    }

    pub fn faster(&mut self) {
        if self.seconds > 1 {
            self.seconds -= 1;
        } else if self.seconds == 1 {
            self.seconds = 0;
            self.milliseconds = 750;
        } else {
            match self.milliseconds {
                10 => self.milliseconds = 1,
                100 => self.milliseconds = 10,
                500 => self.milliseconds = 100,
                750 => self.milliseconds = 500,
                _ => {}
            }
        }
    }
}

impl fmt::Display for TimerInterval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, " {} S + {} ms", self.seconds, self.milliseconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faster_then_slower_sequence() {
        let mut t = TimerInterval::new(2);
        let mut seen = vec![t.get().as_millis()];
        for _ in 0..7 {
            t.faster();
            seen.push(t.get().as_millis());
        }
        assert_eq!(seen, [2000, 1000, 750, 500, 100, 10, 1, 1]);
        let mut back = Vec::new();
        for _ in 0..7 {
            t.slower();
            back.push(t.get().as_millis());
        }
        assert_eq!(back, [10, 100, 500, 750, 1000, 2000, 3000]);
        assert_eq!(t.to_string(), " 3 S + 0 ms");
    }
}
