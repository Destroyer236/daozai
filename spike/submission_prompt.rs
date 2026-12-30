//! 用户点击插件后才生成待发内容。确认绑定这一次任务，撤销、超时或切页均放弃该次提交。
use super::*;
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(in crate::sdk_spike::local) struct Review(Mutex<Option<Submission>>);

struct Submission {
    address: String,
    json: String,
    reply: mpsc::SyncSender<()>,
    created: Instant,
}

const LIMIT: Duration = Duration::from_secs(90);

impl Review {
    pub(in crate::sdk_spike::local) fn pending(&self) -> bool {
        self.0.lock().is_ok_and(|value| value.is_some())
    }

    pub(in crate::sdk_spike::local) fn confirm(
        &self,
        url: &str,
        body: &Value,
        cancelled: &AtomicBool,
        context: Option<&egui::Context>,
    ) -> bool {
        let (reply, decision) = mpsc::sync_channel(1);
        let Some(address) = Url::parse(url).ok().filter(|u| u.scheme() == "https") else {
            return false;
        };
        let created = Instant::now();
        if let Ok(mut slot) = self.0.lock() {
            if cancelled.load(Ordering::Acquire) || slot.is_some() {
                return false;
            }
            *slot = Some(Submission {
                address: format!(
                    "{}{}",
                    address.origin().ascii_serialization(),
                    address.path()
                ),
                json: body.to_string(),
                reply,
                created,
            });
        } else {
            return false;
        }
        if let Some(ctx) = context {
            ctx.request_repaint();
        }
        let approved = loop {
            if cancelled.load(Ordering::Acquire) || created.elapsed() >= LIMIT {
                break false;
            }
            match decision.recv_timeout(Duration::from_millis(100)) {
                Ok(()) => break true,
                Err(mpsc::RecvTimeoutError::Disconnected) => break false,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        };
        if let Ok(mut slot) = self.0.lock() {
            slot.take();
        }
        approved && !cancelled.load(Ordering::Acquire) && created.elapsed() < LIMIT
    }

    fn finish(&self, send: bool) {
        if let Some(item) = self.0.lock().ok().and_then(|mut slot| slot.take()) {
            if send && item.created.elapsed() < LIMIT {
                let _ = item.reply.try_send(());
            }
        }
    }
}

impl LocalPlugins {
    pub(crate) fn draw_submission(&self, card: &Card, id: &str, blocked: bool) -> bool {
        let Some(job) = self.jobs.get(id) else {
            return false;
        };
        let Some(review) = job.submission.as_ref() else {
            return false;
        };
        let Ok(slot) = review.0.lock() else {
            return false;
        };
        let Some(item) = slot.as_ref() else {
            return false;
        };
        if !card.live {
            return true;
        }
        let ctx = card.ui.ctx();
        let cancelled = blocked
            || job.cancelled.load(Ordering::Acquire)
            || item.created.elapsed() >= LIMIT
            || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let choice = if cancelled {
            Some(false)
        } else {
            let can_send = item.created.elapsed() > Duration::from_millis(300);
            ctx.request_repaint_after(Duration::from_millis(if can_send { 1000 } else { 300 }));
            draw_island_prompt(card, "plugin-submit-review", |ui, height| {
                let mut decision = None;
                ui.horizontal(|ui| {
                    ui.strong(crate::tr!("确认发送", "Send data"));
                    if ui.button(crate::tr!("取消", "Cancel")).clicked() {
                        decision = Some(false);
                    }
                    if ui
                        .add_enabled(
                            can_send,
                            egui::Button::new(crate::tr!("仅发这次", "Send once")),
                        )
                        .clicked()
                    {
                        decision = Some(true);
                    }
                });
                egui::ScrollArea::vertical()
                    .max_height((height - 55.).max(28.))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(&item.address).strong()).wrap(),
                        );
                        ui.add(egui::Label::new(egui::RichText::new(&item.json).size(12.)).wrap());
                    });
                decision
            })
            .flatten()
        };
        drop(slot);
        if let Some(send) = choice {
            review.finish(send);
            ctx.request_repaint();
        }
        true
    }
}

#[cfg(test)]
#[test]
fn first_use_submit_is_bound_to_one_payload_and_one_click() {
    for (send, revoke) in [(false, false), (true, true), (true, false)] {
        let review = Review::default();
        let cancelled = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let thread = scope.spawn(|| {
                review.confirm(
                    "https://test.example/translate?token=hidden",
                    &json!({"text":"这一次"}),
                    &cancelled,
                    None,
                )
            });
            let deadline = Instant::now() + Duration::from_secs(4);
            while !review.pending() {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            {
                let slot = review.0.lock().unwrap();
                let value = slot.as_ref().unwrap();
                assert_eq!(value.address, "https://test.example/translate");
                assert_eq!(value.json, json!({"text":"这一次"}).to_string());
            }
            if revoke {
                cancelled.store(true, Ordering::Release);
            }
            review.finish(send);
            assert_eq!(thread.join().unwrap(), send && !revoke);
            assert!(!review.pending());
        });
    }
}
