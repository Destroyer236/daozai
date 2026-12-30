//! 页面悬停意图。页面动画会移动快捷入口，光标静止时不应因此连续翻页。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HoverTarget {
    Page(usize),
    Quota(String),
    Wireless(String),
    #[cfg(feature="sdk-js")]
    Plugin(String),
}

const DWELL: f64 = 0.2;

#[derive(Default)]
pub(crate) struct HoverNavigation {
    pending: Option<(HoverTarget, f64)>,
    selected_at: Option<[f32; 2]>,
}

impl HoverNavigation {
    pub(crate) fn reset(&mut self) {
        *self=Self::default();
    }

    pub(crate) fn manual_input(&mut self,position:Option<[f32;2]>) {
        self.pending=None;
        self.selected_at=position;
    }

    pub(crate) fn observe_position(&mut self,position:Option<[f32;2]>) {
        if let Some(previous)=self.selected_at {
            if position.is_none_or(|p|(p[0]-previous[0]).hypot(p[1]-previous[1])>=2.0) {self.selected_at=None;}
        }
    }

    pub(crate) fn update(&mut self, target:Option<(HoverTarget,[f32;2])>, now:f64)
        -> (Option<HoverTarget>, Option<f64>)
    {
        let Some((target,position))=target else {
            self.pending=None;
            return (None,None);
        };
        if let Some(previous)=self.selected_at {
            // 不允许页面变宽、变高或底栏滚动把另一个按钮移到静止光标下触发切换。
            if (position[0]-previous[0]).hypot(position[1]-previous[1])<2.0 {
                return (None,None);
            }
            self.selected_at=None;
        }
        if self.pending.as_ref().is_none_or(|(old,since)|old!=&target || now<*since) {
            self.pending=Some((target,now));
            return (None,Some(DWELL));
        }
        let since=self.pending.as_ref().unwrap().1;
        let wait=DWELL-(now-since);
        if wait>0.0 {
            return (None,Some(wait));
        }
        self.pending=None;
        self.selected_at=Some(position);
        (Some(target),None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hover_waits_and_restarts_per_target() {
        let mut state=HoverNavigation::default();
        let a=HoverTarget::Page(1);
        let b=HoverTarget::Page(2);
        assert_eq!(state.update(Some((a.clone(),[1.,1.])),0.),(None,Some(DWELL)));
        assert_eq!(state.update(Some((b.clone(),[10.,1.])),0.15),(None,Some(DWELL)));
        assert!(state.update(Some((b.clone(),[10.,1.])),0.3).0.is_none());
        assert_eq!(state.update(Some((b,[10.,1.])),0.36).0,Some(HoverTarget::Page(2)));
        assert_eq!(state.update(Some((a.clone(),[10.,1.])),0.8),(None,None));
        state.update(None,0.9);
        state.observe_position(None);
        assert_eq!(state.update(Some((a.clone(),[30.,1.])),1.),(None,Some(DWELL)));
        assert_eq!(state.update(Some((a,[30.,1.])),1.21).0,Some(HoverTarget::Page(1)));
    }

    #[test]
    fn leaving_or_disabling_cancels_pending_switch() {
        let mut state=HoverNavigation::default();
        let target=HoverTarget::Page(3);
        state.update(Some((target.clone(),[0.,0.])),0.);
        state.update(None,0.15);
        assert_eq!(state.update(Some((target.clone(),[0.,0.])),1.),(None,Some(DWELL)));
        state.reset();
        assert_eq!(state.update(Some((target,[0.,0.])),9.),(None,Some(DWELL)));
    }
}
