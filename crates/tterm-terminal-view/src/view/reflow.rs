//! Coalescing column changes on a terminal with substantial retained history.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{Context, Task};
use tterm_terminal::grid::{CellSize, GridSize};

use super::TerminalView;
use super::frame::FrameData;

// A short history is cheap to resize inline. Rewrapping long rows can
// visit every retained cell even when only a few columns disappeared.
const REFLOW_CELLS: usize = 512 * 1024;
const SETTLE: Duration = Duration::from_millis(40);

#[derive(Default)]
pub(super) enum Reflow {
    #[default]
    Idle,
    Waiting {
        target: GridSize,
        _timer: Task<()>,
    },
    Running(Arc<FrameData>),
}

impl Reflow {
    /// Only a timer can be cancelled. A started resize must finish before
    /// another writer changes the dimensions of the same model.
    pub(super) fn cancel_wait(&mut self) {
        if matches!(self, Self::Waiting { .. }) {
            *self = Self::Idle;
        }
    }

    pub(super) fn preview(&self) -> Option<&Arc<FrameData>> {
        match self {
            Self::Running(frame) => Some(frame),
            _ => None,
        }
    }
}

impl TerminalView {
    /// Keeps rendering live output at the committed size until the drag settles.
    pub(super) fn defer_reflow(
        &mut self,
        target: GridSize,
        cx: &mut Context<Self>,
    ) -> Option<GridSize> {
        let current = self.last_grid?;
        if current.columns == target.columns || self.last_frame.is_none() {
            self.reflow.cancel_wait();
            return None;
        }
        if let Reflow::Waiting {
            target: pending, ..
        } = self.reflow
            && pending == target
        {
            return Some(current);
        }
        self.reflow.cancel_wait();
        let frame = self.last_frame.as_ref()?;
        if frame
            .snapshot
            .history_size()
            .saturating_mul(current.columns)
            < REFLOW_CELLS
        {
            return None;
        }
        let delay = cx.background_executor().timer(SETTLE);
        let timer = cx.spawn(async move |weak, cx| {
            delay.await;
            let _ = weak.update(cx, |view, cx| view.start_reflow(target, cx));
        });
        self.reflow = Reflow::Waiting {
            target,
            _timer: timer,
        };
        Some(current)
    }

    fn start_reflow(&mut self, target: GridSize, cx: &mut Context<Self>) {
        let Some(frame) = self.last_frame.clone() else {
            self.reflow.cancel_wait();
            return;
        };
        let cell = frame.metrics.model_cell_size();
        self.reflow = Reflow::Running(frame);
        self.smooth.cancel();
        self.smooth_cursor.cancel();
        let terminal = Arc::clone(&self.terminal);
        let work = cx.background_executor().spawn(async move {
            terminal.resize(target, cell);
        });
        cx.spawn(async move |weak, cx| {
            work.await;
            let _ = weak.update(cx, |view, cx| view.finish_reflow(target, cell, cx));
        })
        .detach();
    }

    fn finish_reflow(&mut self, target: GridSize, cell: CellSize, cx: &mut Context<Self>) {
        self.reflow = Reflow::Idle;
        self.last_grid = Some(target);
        self.predictive_echo = None;
        self.smooth_cursor.cancel();
        if let Some(resize) = &self.resize {
            resize(target, cell);
        }
        self.stats.resizes = self.stats.resizes.saturating_add(1);
        // The bounds may have changed while the worker was running. A fresh
        // measurement also consumes output that arrived during the preview.
        if self.visible {
            self.invalidate(cx);
        }
    }
}

#[cfg(test)]
mod tests;
