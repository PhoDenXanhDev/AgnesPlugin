use std::time::{Duration, Instant};

pub(crate) const HOLD: Duration = Duration::from_secs(3);
pub(crate) const SLOP_RATIO: f32 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Finger {
    pub(crate) id: i32,
    pub(crate) x: f32,
    pub(crate) y: f32,
}

#[derive(Debug)]
enum State {
    Idle,
    Holding { since: Instant, start: [Finger; 2] },
    Done,
}

#[derive(Debug)]
pub(crate) struct TwoFingerHold {
    state: State,
}

impl TwoFingerHold {
    pub(crate) const fn new() -> Self {
        Self { state: State::Idle }
    }

    pub(crate) fn update(&mut self, fingers: &[Finger], slop: f32, now: Instant) -> bool {
        match (fingers.len(), &self.state) {
            (0, _) => self.state = State::Idle,
            (1, State::Holding { .. }) => self.state = State::Idle,
            (2, State::Idle) => {
                self.state = State::Holding {
                    since: now,
                    start: [fingers[0], fingers[1]],
                }
            }
            (2, State::Holding { since, start }) => {
                let still = fingers.iter().all(|f| {
                    start
                        .iter()
                        .find(|s| s.id == f.id)
                        .is_some_and(|s| (f.x - s.x).hypot(f.y - s.y) <= slop)
                });
                if !still {
                    self.state = State::Done;
                } else if now.duration_since(*since) >= HOLD {
                    self.state = State::Done;
                    return true;
                }
            }
            (n, _) if n > 2 => self.state = State::Done,
            _ => {}
        }
        false
    }

    pub(crate) fn poll(&mut self, now: Instant) -> bool {
        if let State::Holding { since, .. } = self.state {
            if now.duration_since(since) >= HOLD {
                self.state = State::Done;
                return true;
            }
        }
        false
    }

    pub(crate) fn holding(&self) -> bool {
        matches!(self.state, State::Holding { .. })
    }
}

#[cfg(test)]
mod tests;
