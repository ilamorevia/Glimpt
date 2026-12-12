//! 所有过渡共用一个按需运行的窗口定时器；以实际经过时间采样，卡顿后不补帧。

use super::layout::{NAV_STEP, NAV_TOP};
use super::view::{Action, Page};
use std::time::Instant;

pub(super) struct Motion {
    pub enabled: bool,
    open: Instant,
    slide: Option<(Instant, Page)>,
    hover: Option<(Instant, Option<Action>)>,
    toggle: Option<(Instant, Action)>,
    cat: Option<Instant>,
}

pub(super) struct Frame {
    pub open: f32,
    pub slide: f32,
    pub nav_y: f32,
    pub frame: usize,
    pub running: bool,
    hover: (f32, Option<Action>),
    switch: (f32, Option<Action>),
}

impl Motion {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            open: Instant::now(),
            slide: None,
            hover: None,
            toggle: None,
            cat: None,
        }
    }

    pub fn navigate(&mut self, from: Page) {
        self.slide = Some((Instant::now(), from));
    }
    pub fn toggle(&mut self, action: Action) {
        self.toggle = Some((Instant::now(), action));
    }
    pub fn play(&mut self) {
        self.cat = Some(Instant::now());
    }
    pub fn hover(&mut self, previous: Option<Action>, current: Option<Action>) {
        self.hover = Some((Instant::now(), previous));
        if current == Some(Action::Mascot) {
            self.play();
        }
    }

    pub fn sample(&self, page: Page) -> Frame {
        let mut running = false;
        let mut at = |start: Instant, ms: f32| {
            let t = start.elapsed().as_secs_f32() * 1000.0 / ms;
            if !self.enabled || t >= 1.0 {
                return 1.0;
            }
            running = true;
            1.0 - (1.0 - t).powi(3)
        };
        let open = at(self.open, 160.0);
        let (slide, index) = self.slide.map_or((1.0, page as u8 as f32), |(time, from)| {
            let start = from as u8 as f32;
            (
                at(time, 150.0),
                start + (page as u8 as f32 - start) * at(time, 160.0),
            )
        });
        let hover = self
            .hover
            .map_or((1.0, None), |(time, previous)| (at(time, 100.0), previous));
        let switch = self.toggle.map_or((1.0, None), |(time, action)| {
            (at(time, 180.0), Some(action))
        });
        let frame = self
            .cat
            .filter(|_| self.enabled)
            .map(|t| (t.elapsed().as_millis() / 60) as usize)
            .filter(|i| *i < 27);
        Frame {
            open,
            slide,
            nav_y: NAV_TOP as f32 + index * NAV_STEP as f32,
            frame: frame.unwrap_or(0),
            running: running || frame.is_some(),
            hover,
            switch,
        }
    }
}

impl Frame {
    pub fn hover(&self, action: Action, current: Option<Action>) -> f32 {
        if current == Some(action) {
            self.hover.0
        } else if self.hover.1 == Some(action) {
            1.0 - self.hover.0
        } else {
            0.0
        }
    }

    pub fn toggle(&self, action: Action, end: f32) -> f32 {
        if self.switch.1 != Some(action) {
            end
        } else if end == 0.0 {
            1.0 - self.switch.0
        } else {
            self.switch.0
        }
    }
}
