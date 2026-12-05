//! Replay navigation reads only the observation journal. Playback compresses idle time.
use crate::core::executable_workflow::ObservedEvent;
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
struct Playback {
    position: usize,
    rate: u32,
    next: Option<Instant>,
}

impl Playback {
    fn at(position: usize) -> Self {
        Self {
            position,
            rate: 1,
            next: None,
        }
    }

    fn interval(self) -> Duration {
        Duration::from_millis(1000 / u64::from(self.rate))
    }

    fn seek(&mut self, position: usize) {
        self.next = None;
        self.position = position;
    }

    fn play(&mut self, now: Instant, length: usize) {
        if length == 0 {
            return;
        }
        if self.position >= length {
            self.position = 0;
        }
        self.next = Some(now + self.interval());
    }

    fn advance(&mut self, now: Instant, length: usize) {
        self.position = self.position.min(length);
        let Some(next) = self.next else { return };
        if self.position == length {
            self.next = None;
        } else if now >= next {
            let interval = self.interval();
            let late = now.duration_since(next);
            let steps = 1 + late.as_millis() / interval.as_millis();
            let remaining = length - self.position;
            if steps >= remaining as u128 {
                self.seek(length);
            } else {
                self.position += steps as usize;
                let remainder =
                    Duration::from_nanos((late.as_nanos() % interval.as_nanos()) as u64);
                self.next = Some(now + interval - remainder);
            }
        }
    }
}

pub(super) fn paint(ui: &mut egui::Ui, id: egui::Id, events: &[ObservedEvent]) -> Option<usize> {
    let mut replay = ui.data_mut(|d| d.get_temp::<Playback>(id));
    ui.horizontal(|ui| {
        if ui.selectable_label(replay.is_none(), "Live").clicked() {
            replay = None;
        }
        if ui.selectable_label(replay.is_some(), "Replay").clicked() && replay.is_none() {
            replay = Some(Playback::at(events.len()));
        }
    });
    let Some(mut playback) = replay else {
        ui.data_mut(|d| d.remove::<Playback>(id));
        return None;
    };
    let now = Instant::now();
    let length = events.len();
    playback.advance(now, length);
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(playback.position > 0, egui::Button::new("Previous event"))
            .clicked()
        {
            playback.seek(playback.position - 1);
        }
        let playing = playback.next.is_some();
        if ui
            .add_enabled(
                length > 0,
                egui::Button::new(if playing { "Pause" } else { "Play" }),
            )
            .clicked()
        {
            if playing {
                playback.next = None;
            } else {
                playback.play(now, length);
            }
        }
        if ui
            .add_enabled(playback.position < length, egui::Button::new("Next event"))
            .clicked()
        {
            playback.seek(playback.position + 1);
        }
        egui::ComboBox::from_id_salt(id.with("speed"))
            .selected_text(format!("{} events/s", playback.rate))
            .show_ui(ui, |ui| {
                for rate in [1, 2, 4, 8] {
                    if ui
                        .selectable_value(&mut playback.rate, rate, format!("{rate} events/s"))
                        .changed()
                        && playback.next.is_some()
                    {
                        playback.next = Some(now + playback.interval());
                    }
                }
            });
    });
    let mut position = playback.position;
    if ui
        .add(egui::Slider::new(&mut position, 0..=length).text("Event"))
        .changed()
    {
        playback.seek(position);
    }
    if let Some(event) = playback.position.checked_sub(1).and_then(|i| events.get(i)) {
        let elapsed = event.observed_at - events[0].observed_at;
        ui.label(format!(
            "Recorded {} · {} s from first event",
            event.observed_at.to_rfc3339(),
            elapsed.num_seconds()
        ));
    } else {
        ui.label("Before the first recorded event");
    }
    if let Some(next) = playback.next {
        ui.ctx()
            .request_repaint_after(next.saturating_duration_since(Instant::now()));
    }
    ui.data_mut(|d| d.insert_temp(id, playback));
    Some(playback.position)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_keeps_its_rate_across_delayed_frames_and_stops_at_the_last_event() {
        let start = Instant::now();
        let mut playback = Playback::at(5);
        playback.rate = 4;
        playback.play(start, 5);
        assert_eq!(playback.position, 0);
        playback.advance(start + Duration::from_millis(810), 5);
        assert_eq!(playback.position, 3);
        assert_eq!(playback.next, Some(start + Duration::from_secs(1)));
        playback.advance(start + Duration::from_secs(2), 5);
        assert_eq!(playback.position, 5);
        assert!(playback.next.is_none());
        playback.advance(start + Duration::from_secs(3), 6);
        assert_eq!(playback.position, 5);
    }

    #[test]
    fn seeking_pauses_at_the_selected_prefix_until_explicitly_resumed() {
        let start = Instant::now();
        let mut playback = Playback::at(30);
        playback.play(start, 50);
        playback.seek(14);
        playback.advance(start + Duration::from_secs(60), 50);
        assert_eq!(playback.position, 14);
        playback.play(start, 50);
        playback.advance(start + Duration::from_secs(1), 50);
        assert_eq!(playback.position, 15);
        playback.advance(start + Duration::from_secs(60), 0);
        playback.play(start, 0);
        assert_eq!(playback.position, 0);
        assert!(playback.next.is_none());
    }
}

#[cfg(test)]
mod interaction;
