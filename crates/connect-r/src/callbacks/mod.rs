mod auth;
mod chat;
mod media;
mod messages;
pub(crate) mod settings;
mod tickets;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use app_model::AppController;

use crate::bridge::UiModels;
use crate::settings::UiSettings;
use crate::MainWindow;

pub(crate) struct CallbackContext<'a> {
    pub(crate) ui: &'a MainWindow,
    pub(crate) controller: &'a Arc<AppController>,
    pub(crate) models: &'a Rc<RefCell<UiModels>>,
    pub(crate) ui_settings_rc: &'a Rc<RefCell<UiSettings>>,
    pub(crate) settings_path: &'a PathBuf,
    pub(crate) demo_mode: bool,
}

pub(crate) fn wire_all(ctx: &CallbackContext<'_>) {
    auth::bind(ctx);
    chat::bind(ctx);
    messages::bind(ctx);
    media::bind(ctx);
    tickets::bind(ctx);
    settings::bind(ctx);
}
