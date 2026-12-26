//! The notifications of service workers (servo-script's `kept_notices.rs`), for the embedder to
//! have the desktop show: `registration.showNotification()`, mostly for a push message, and
//! mostly with no page of the site there.

use net_traits::service_workers::keeper::About;
use script::kept_notices::{happened, set_desktop, Desktop, Happened, Shown};

use crate::{Config, Frame, Notice, Permission, PermissionQuestion, SiteNotice, SiteNoticeSink};

type Permissions = std::sync::Arc<dyn Fn(&PermissionQuestion) -> Option<bool> + Send + Sync>;

struct Embedder {
    sink: Option<SiteNoticeSink>,
    permissions: Option<Permissions>,
}

impl Desktop for Embedder {
    fn may_show(&self, whose: &About) -> bool {
        let question = PermissionQuestion { page: &whose.origin, what: Permission::Notifications, private: whose.private };
        self.sink.is_some() && self.permissions.as_ref().is_some_and(|permissions| permissions(&question) == Some(true))
    }

    fn show(&self, shown: Shown) {
        let Some(sink) = &self.sink else { return };
        let private = shown.registration.private;
        let notice = Notice {
            id: shown.id,
            origin: shown.registration.origin,
            title: shown.title,
            body: shown.body,
            icon: shown.icon.map(|icon| Frame { width: icon.width, height: icon.height, pixels: icon.pixels }),
            stays: shown.stays,
            silent: shown.silent,
            buttons: shown.buttons,
        };
        sink(SiteNotice::Show { notice, private });
    }

    fn take_away(&self, id: u64) {
        if let Some(sink) = &self.sink {
            sink(SiteNotice::Close(id));
        }
    }
}

/// Before the engine starts.
pub(crate) fn install(config: &Config) {
    set_desktop(std::sync::Arc::new(Embedder { sink: config.site_notices.clone(), permissions: config.permissions.clone() }));
}

/// The user clicked one ([`SiteNotice::Show`]), or this one of its buttons.
pub fn site_notice_clicked(id: u64, button: Option<usize>) {
    happened(id, Happened::Clicked(button));
}

/// It is not shown any more, or could not be.
pub fn site_notice_gone(id: u64) {
    happened(id, Happened::Gone);
}
