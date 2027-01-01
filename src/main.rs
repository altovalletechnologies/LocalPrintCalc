mod core;
mod orca;
mod pdf;
mod ui;

use crate::{core::Store, ui::Ui};
use adw::prelude::*;
use gtk::{gdk, glib};
use std::{cell::RefCell, rc::Rc};

const APP_ID: &str = "ar.taller3d.Presupuestos";

fn main() -> glib::ExitCode {
    glib::set_application_name("LocalPrintCalc");
    let application = adw::Application::builder().application_id(APP_ID).build();
    application.connect_startup(|_| {
        let provider = gtk::CssProvider::new();
        provider.load_from_data(include_str!("style.css"));
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });
    let state = Rc::new(RefCell::new(None::<Rc<Ui>>));
    let active = state.clone();
    application.connect_activate(move |app| {
        if let Some(ui) = active.borrow().as_ref() {
            ui.window.present();
            return;
        }
        let path = glib::user_data_dir()
            .join("taller-3d")
            .join("taller.sqlite3");
        match Store::open(&path) {
            Ok(store) => {
                let ui = Ui::new(app, store);
                ui.window.present();
                active.replace(Some(ui));
            }
            Err(error) => {
                let window = adw::ApplicationWindow::builder()
                    .application(app)
                    .title("LocalPrintCalc")
                    .build();
                let panel = adw::StatusPage::builder()
                    .title("No se pudo abrir la base de datos")
                    .description(&error)
                    .icon_name("dialog-error-symbolic")
                    .build();
                window.set_content(Some(&panel));
                window.present();
            }
        }
    });
    application.connect_window_removed(move |_, window| {
        let remove = state
            .borrow()
            .as_ref()
            .is_some_and(|ui| ui.window.upcast_ref::<gtk::Window>() == window);
        if remove {
            state.borrow_mut().take();
        }
    });
    application.run()
}
