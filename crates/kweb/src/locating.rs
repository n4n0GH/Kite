//! Pages that want to know where the user is: what they have asked and not been told, for each
//! view. The browser is told when one waits and when none does any more, and what it says is
//! for all that wait.
//!
//! On the engine's thread.

use crate::{Event, Shared, Whereabouts};
use servo::{GeolocationDelegate, GeolocationError, GeolocationPositionData, GeolocationWatchId, PositionRequest, PositionWatch, WebView, WebViewId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Default)]
struct Waiting {
    once: Vec<PositionRequest>,
    /// With what each was told last: it hears of what has changed.
    watches: Vec<(PositionWatch, Option<Whereabouts>)>,
}

impl Waiting {
    fn is_empty(&self) -> bool {
        self.once.is_empty() && self.watches.is_empty()
    }

    fn exact(&self) -> bool {
        self.once.iter().any(|request| request.options().high_accuracy) || self.watches.iter().any(|(watch, _)| watch.options().high_accuracy)
    }
}

thread_local! {
    static WAITING: RefCell<HashMap<WebViewId, Waiting>> = RefCell::new(HashMap::new());
}

/// For a view.
pub(crate) struct Delegate(pub Arc<Shared>);

impl Delegate {
    fn add(&self, view: WebViewId, add: impl FnOnce(&mut Waiting)) {
        let exact = WAITING.with_borrow_mut(|all| {
            let waiting = all.entry(view).or_default();
            add(waiting);
            waiting.exact()
        });
        self.0.push(Event::Locating(Some(exact)));
    }
}

impl GeolocationDelegate for Delegate {
    fn request_position(&self, view: WebView, request: PositionRequest) {
        self.add(view.id(), |waiting| waiting.once.push(request));
    }

    fn start_watch(&self, view: WebView, watch: PositionWatch) {
        self.add(view.id(), |waiting| waiting.watches.push((watch, None)));
    }

    fn stop_watch(&self, view: WebView, id: &GeolocationWatchId) {
        let over = WAITING.with_borrow_mut(|all| {
            let Some(waiting) = all.get_mut(&view.id()) else { return false };
            waiting.watches.retain(|(watch, _)| watch.id() != *id);
            waiting.is_empty() && all.remove(&view.id()).is_some()
        });
        if over {
            self.0.push(Event::Locating(None));
        }
    }
}

/// The browser's answer.
pub(crate) fn tell(view: WebViewId, place: Result<Whereabouts, String>) {
    let told = place.is_ok();
    let over = WAITING.with_borrow_mut(|all| {
        let Some(waiting) = all.get_mut(&view) else { return false };
        let once = std::mem::take(&mut waiting.once);
        match place {
            Ok(here) => {
                let place = GeolocationPositionData {
                    accuracy: here.accuracy,
                    latitude: here.latitude,
                    longitude: here.longitude,
                    altitude: here.altitude,
                    altitude_accuracy: here.altitude_accuracy,
                    heading: here.heading,
                    speed: here.speed,
                };
                once.into_iter().for_each(|request| request.success(place.clone()));
                for (watch, told) in &mut waiting.watches {
                    if told.replace(here) != Some(here) {
                        watch.update(place.clone());
                    }
                }
            }
            Err(why) => {
                let error = || GeolocationError::position_unavailable(why.clone());
                once.into_iter().for_each(|request| request.failure(error()));
                waiting.watches.iter().for_each(|(watch, _)| watch.error(error()));
            }
        }
        waiting.is_empty() && all.remove(&view).is_some()
    });
    let Some(shared) = crate::downloads::view(view) else { return };
    if !told {
        shared.push(Event::NoPlace);
    }
    if over {
        shared.push(Event::Locating(None));
    }
}

/// The view is closed.
pub(crate) fn forget(view: WebViewId) {
    WAITING.with_borrow_mut(|all| all.remove(&view));
}
