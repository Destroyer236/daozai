//! 长按调整状态画布顶层分组的顺序。

use super::{geometry::Transform, hit::{self, Input, NodeKey}, motion::{num, LiveResult}};
use crate::plugin_canvas::{Kind, Node, live::Hit};
use eframe::egui::{self, Pos2, Rect, Vec2, vec2};
use std::collections::BTreeMap;
use std::time::Duration;

const HOLD: f64 = 0.24;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reorder {
    pub from: String,
    pub to: String,
}

pub(super) struct Slot {
    index: usize,
    key: NodeKey,
    item: String,
    click: Option<String>,
    rect: Rect,
}

pub(super) fn slots(input: &Input<'_, '_>, nodes: &[Node]) -> Vec<Slot> {
    let root = Transform::at(input.c.s, input.area.min);
    nodes.iter().enumerate().filter_map(|(index, node)| {
        let Some(Hit::Reorder { click }) = &node.hit else { return None };
        let rect = hit::bounds(input.c, node, root);
        (rect.is_positive() && rect.intersects(input.area)).then(|| Slot {
            index,
            key: hit::key(input.id, index, node),
            item: node.id.clone().unwrap_or_default(),
            click: click.clone(),
            rect,
        })
    }).collect()
}

#[derive(Clone)]
struct Gesture {
    from: String,
    target: String,
    start: Pos2,
    since: f64,
    lifted: bool,
    released: Option<f64>,
}

#[derive(Clone, Default)]
pub(super) struct State {
    gesture: Option<Gesture>,
    offsets: BTreeMap<String, Vec2>,
    last_frame: Option<f64>,
}

impl State {
    pub fn was_previewing(&self) -> bool {
        self.gesture.as_ref().is_some_and(|gesture| gesture.lifted)
    }

    pub fn update(
        &mut self,
        input: &Input<'_, '_>,
        slots: &[Slot],
        top_hit: Option<NodeKey>,
        time: f64,
        result: &mut LiveResult,
    ) -> bool {
        if !input.options.allow_action || slots.is_empty() {
            *self = Self::default();
            return false;
        }
        let (pointer, pressed, down, released, cancel) = input.c.ui.input(|state| {
            (state.pointer.interact_pos(), state.pointer.primary_pressed(), state.pointer.primary_down(),
                state.pointer.primary_released(), state.key_pressed(egui::Key::Escape))
        });
        if cancel {
            *self = Self::default();
            return false;
        }
        if pressed {
            if let Some((slot, point)) = slots.iter().find(|slot| Some(slot.key) == top_hit).zip(pointer) {
                self.gesture = Some(Gesture {
                    from: slot.item.clone(),
                    target: slot.item.clone(),
                    start: point,
                    since: time,
                    lifted: false,
                    released: None,
                });
                self.offsets.clear();
                self.last_frame = Some(time);
            }
        }
        let Some(gesture) = &mut self.gesture else { return false };
        let Some(from) = slots.iter().position(|slot| slot.item == gesture.from) else {
            *self = Self::default();
            return false;
        };
        let grid = slots.iter().fold(Rect::NOTHING, |rect, slot| rect.union(slot.rect));
        let point_in_grid = pointer.filter(|p| grid.contains(*p) && input.area.contains(*p));
        if gesture.released.is_none() {
            if !down && !released {
                *self = Self::default();
                return false;
            }
            if !gesture.lifted {
                let held = time - gesture.since;
                gesture.lifted = held >= HOLD
                    || pointer.is_some_and(|p| p.distance(gesture.start) > 6.0 * input.c.s);
                if !gesture.lifted && !released {
                    result.repaint_after = Some(result.repaint_after.unwrap_or(Duration::MAX)
                        .min(Duration::from_secs_f64((HOLD - held).max(0.0))));
                }
            }
            if gesture.lifted {
                if let Some(p) = point_in_grid {
                    if let Some(slot) = slots.iter().min_by(|a, b| {
                        a.rect.center().distance_sq(p).total_cmp(&b.rect.center().distance_sq(p))
                    }) {
                        gesture.target.clone_from(&slot.item);
                    }
                }
                if released {
                    if point_in_grid.is_none() {
                        gesture.target.clone_from(&gesture.from);
                    }
                    if gesture.target != gesture.from {
                        result.reorder = Some(Reorder { from: gesture.from.clone(), to: gesture.target.clone() });
                    }
                    gesture.released = Some(time);
                }
            } else if released {
                if Some(slots[from].key) == top_hit {
                    result.hit = slots[from].click.clone().map(Hit::Action);
                }
                *self = Self::default();
                return true;
            }
        }

        if !gesture.lifted { return true; }
        let after_release = gesture.released.map(|at| time - at);
        if after_release.is_some_and(|elapsed| elapsed >= 0.9) {
            *self = Self::default();
            return false;
        }
        if after_release.is_some_and(|elapsed| elapsed >= 0.52) {
            // 脚本未能保存时，预览恢复为已保存的顺序。
            gesture.target.clone_from(&gesture.from);
        }
        let to = slots.iter().position(|slot| slot.item == gesture.target).unwrap_or(from);
        let dt = (time - self.last_frame.replace(time).unwrap_or(time)).clamp(0.0, 0.05) as f32;
        let easing = 1.0 - (-dt * 22.0).exp();
        for (i, slot) in slots.iter().enumerate() {
            let next = if i == from { to }
                else if from < i && i <= to { i - 1 }
                else if to <= i && i < from { i + 1 }
                else { i };
            let destination = (slots[next].rect.center() - slot.rect.center()) / input.c.s;
            let offset = self.offsets.entry(slot.item.clone()).or_default();
            if i == from && after_release.is_none() {
                if let Some(pointer) = pointer {
                    *offset = (pointer - gesture.start) / input.c.s - vec2(0.0, 5.0);
                }
            } else {
                let rate = if i == from { 1.0 - (-dt * 38.0).exp() } else { easing };
                *offset += (destination - *offset) * rate;
            }
        }
        result.dragging = after_release.is_none();
        result.animating = true;
        if result.dragging { input.c.ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing); }
        true
    }

    pub fn paint(&self, nodes: &mut [Node], slots: &[Slot], time: f64) {
        let Some(gesture) = self.gesture.as_ref().filter(|gesture| gesture.lifted) else { return };
        let mut raised = None;
        for slot in slots {
            let Some(offset) = self.offsets.get(&slot.item) else { continue };
            let Kind::Group { translate, scale, clip: Some(clip), .. } = &mut nodes[slot.index].kind else { continue };
            let mut offset = *offset;
            if gesture.from == slot.item {
                let factor = gesture.released.map_or(1.09, |released| {
                    let t = (time - released).max(0.0) as f32;
                    1.0 + 0.09 * (-16.0 * t).exp() * (34.0 * t).cos()
                });
                let center = vec2(clip[0].initial() + clip[2].initial() * 0.5, clip[1].initial() + clip[3].initial() * 0.5);
                offset += center * ((1.0 - factor) * scale.initial());
                *scale = num(scale.initial() * factor);
                raised = Some(slot.index);
            }
            *translate = [num(translate[0].initial() + offset.x), num(translate[1].initial() + offset.y)];
        }
        if let Some(index) = raised {
            nodes[index..].rotate_left(1);
        }
    }
}
