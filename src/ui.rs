//! Interfaz nativa de LocalPrintCalc.
use adw::prelude::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use gtk::{gdk, gdk_pixbuf, gio, glib, pango};
use serde::Serialize;
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc,
    thread,
    time::Duration,
};

use crate::{
    core::{
        Commercial, Draft, FIELDS, Fallible, Fields, Filament, Job, PRINTER_FIELDS, Reference,
        Store, calculate, err, money, number, today,
    },
    orca::{self, Estimate, Plates},
    pdf::{self, PALETTES, Template},
};

const PAGES: &[(&str, &str, &str)] = &[
    (
        "calculator",
        "Calculadora",
        "accessories-calculator-symbolic",
    ),
    ("history", "Presupuestos", "document-open-recent-symbolic"),
    ("products", "Productos", "package-x-generic-symbolic"),
    ("profiles", "Perfiles", "preferences-system-symbolic"),
    (
        "template",
        "Personalizar PDF",
        "applications-graphics-symbolic",
    ),
];

fn column(spacing: i32, class: &str) -> gtk::Box {
    let widget = gtk::Box::new(gtk::Orientation::Vertical, spacing);
    if !class.is_empty() {
        widget.add_css_class(class);
    }
    widget
}
fn row(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}
fn label(text: &str, class: &str) -> gtk::Label {
    let widget = gtk::Label::new(Some(text));
    widget.set_xalign(0.);
    widget.set_wrap(true);
    if !class.is_empty() {
        widget.add_css_class(class);
    }
    widget
}
fn button(text: &str, class: &str) -> gtk::Button {
    let widget = gtk::Button::with_label(text);
    if !class.is_empty() {
        widget.add_css_class(class);
    }
    widget
}
fn card(title: &str) -> gtk::Box {
    let widget = column(12, "card");
    widget.add_css_class("panel");
    if !title.is_empty() {
        widget.append(&label(title, "section-title"));
    }
    widget
}
fn scroll(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(child)
        .build()
}
fn clear(parent: &gtk::Box) {
    while let Some(child) = parent.first_child() {
        parent.remove(&child);
    }
}
fn labelled(title: &str, input: &impl IsA<gtk::Widget>) -> gtk::Box {
    let container = column(4, "");
    let caption = label(title, "field-label");
    caption.set_mnemonic_widget(Some(input));
    input
        .as_ref()
        .update_property(&[gtk::accessible::Property::Label(title)]);
    container.append(&caption);
    container.append(input);
    container
}
fn dropdown(options: &[&str], title: &str) -> gtk::DropDown {
    let choice = gtk::DropDown::from_strings(options);
    choice.set_hexpand(true);
    choice.update_property(&[gtk::accessible::Property::Label(title)]);
    choice
}
fn choice(widget: &gtk::DropDown) -> String {
    widget
        .selected_item()
        .and_downcast::<gtk::StringObject>()
        .map_or_else(String::new, |s| s.string().to_string())
}
fn set_options(drop: &gtk::DropDown, placeholder: &str, names: &[String]) {
    let options: Vec<_> = std::iter::once(placeholder)
        .chain(names.iter().map(String::as_str))
        .collect();
    drop.set_model(Some(&gtk::StringList::new(&options)));
    drop.set_selected(0);
}
fn entry(initial: &str, length: i32, width: i32) -> gtk::Entry {
    gtk::Entry::builder()
        .text(initial)
        .hexpand(true)
        .max_length(length)
        .width_chars(width)
        .max_width_chars(width + 7)
        .build()
}
fn grid() -> gtk::Grid {
    gtk::Grid::builder()
        .column_spacing(10)
        .row_spacing(10)
        .column_homogeneous(true)
        .build()
}
fn file_dialog(
    title: &str,
    filter_name: &str,
    patterns: &[&str],
    mime: &[&str],
) -> gtk::FileDialog {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(filter_name));
    for pattern in patterns {
        filter.add_pattern(pattern);
    }
    for kind in mime {
        filter.add_mime_type(kind);
    }
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    gtk::FileDialog::builder()
        .title(title)
        .modal(true)
        .filters(&filters)
        .build()
}
fn dismissed(error: &glib::Error) -> bool {
    error.matches(gtk::DialogError::Dismissed) || error.matches(gio::IOErrorEnum::Cancelled)
}

#[derive(Clone)]
struct Spool {
    pane: gtk::Box,
    profile: gtk::DropDown,
    name: gtk::Entry,
    grams: gtk::Entry,
    rate: gtk::Entry,
}
impl Spool {
    fn data(&self) -> Filament {
        Filament {
            name: self.name.text().trim().into(),
            grams: self.grams.text().trim().into(),
            rate: self.rate.text().trim().into(),
        }
    }
}
struct CostLine {
    row: gtk::Box,
    amount: gtk::Label,
}
impl CostLine {
    fn new(title: &str, strong: bool) -> Self {
        let r = row(10);
        r.add_css_class("line-item");
        let class = if strong { "heading" } else { "" };
        let name = label(title, class);
        name.set_hexpand(true);
        let amount = label("", class);
        r.append(&name);
        r.append(&amount);
        Self { row: r, amount }
    }
}

pub struct Ui {
    pub window: adw::ApplicationWindow,
    overlay: adw::ToastOverlay,
    stack: gtk::Stack,
    store: Store,
    entries: HashMap<&'static str, gtk::Entry>,
    navigation: RefCell<HashMap<&'static str, gtk::Button>>,
    archive: HashMap<&'static str, gtk::Box>,
    spools: RefCell<Vec<Spool>>,
    spool_box: gtk::Box,
    materials: RefCell<Vec<String>>,
    printers: gtk::DropDown,
    factors: RefCell<Vec<(&'static str, gtk::Button)>>,
    import_status: gtk::Label,
    costs: Vec<CostLine>,
    price: gtk::Label,
    unit: gtk::Label,
    error: gtk::Label,
    save: gtk::Button,
    product: gtk::Button,
    export: gtk::Button,
    busy: Cell<bool>,
    loading: Cell<bool>,
    saved: RefCell<Option<Reference>>,
    draft_timer: RefCell<Option<glib::SourceId>>,
    draft_dirty: Cell<bool>,
    pdf_settings: RefCell<Template>,
    template: OnceCell<TemplatePage>,
    preview_timer: RefCell<Option<glib::SourceId>>,
}
impl Ui {
    pub fn new(app: &adw::Application, store: Store) -> Rc<Self> {
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("LocalPrintCalc")
            .default_width(1210)
            .default_height(855)
            .build();
        window.set_size_request(825, 570);
        let entries = FIELDS
            .iter()
            .map(|&(key, _, initial)| {
                let input = entry(initial, if key == "notes" { 240 } else { 80 }, 8);
                if ![
                    "business",
                    "customer",
                    "piece",
                    "notes",
                    "customer_phone",
                    "customer_address",
                    "delivery",
                ]
                .contains(&key)
                {
                    input.set_input_purpose(gtk::InputPurpose::Number);
                }
                (key, input)
            })
            .collect();
        let lines = [
            "Filamento",
            "Electricidad",
            "Desgaste y repuestos",
            "Amortización de la impresora",
            "Recargo por fallos",
            "Mano de obra",
            "Diseño",
            "Acabado",
            "Embalaje",
            "Insumos",
            "Envío",
            "Costo estimado",
            "Ganancia estimada",
        ];
        let pdf_settings = store.get("settings", "pdf");
        let invalid_template = pdf_settings.as_ref().err().cloned();
        let ui = Rc::new(Self {
            window,
            entries,
            store,
            overlay: adw::ToastOverlay::new(),
            stack: gtk::Stack::builder()
                .hexpand(true)
                .hhomogeneous(false)
                .vhomogeneous(false)
                .build(),
            navigation: RefCell::default(),
            archive: ["history", "products", "profiles"]
                .into_iter()
                .map(|page| (page, column(10, "workspace")))
                .collect(),
            spools: RefCell::default(),
            spool_box: column(11, ""),
            materials: RefCell::default(),
            printers: dropdown(&["Elegir perfil"], "Perfil de impresora"),
            factors: RefCell::default(),
            import_status: label("", "dim-label"),
            costs: lines
                .iter()
                .enumerate()
                .map(|(i, s)| CostLine::new(s, i == 11))
                .collect(),
            price: label("AR$ 0,00", "total-number"),
            unit: label("", ""),
            error: label("", "error"),
            save: button("Guardar presupuesto", ""),
            product: button("Guardar como producto", "flat"),
            export: button("Exportar PDF", "suggested-action"),
            busy: Cell::new(false),
            loading: Cell::new(true),
            saved: RefCell::default(),
            draft_timer: RefCell::default(),
            draft_dirty: Cell::new(false),
            preview_timer: RefCell::default(),
            pdf_settings: RefCell::new(pdf_settings.ok().flatten().unwrap_or_default()),
            template: OnceCell::new(),
        });
        ui.build();
        match ui.store.get::<Draft>("settings", "draft") {
            Ok(Some(draft)) => ui.load(&draft.data, draft.saved),
            Ok(None) => ui.add_spool(&Filament::default()),
            Err(error) => {
                ui.add_spool(&Filament::default());
                ui.alert("No se pudo leer el borrador", &error);
            }
        }
        ui.loading.set(false);
        ui.update();
        if let Some(error) = invalid_template {
            ui.alert("No se pudo leer la plantilla PDF", &error);
        }
        let weak = Rc::downgrade(&ui);
        ui.window.connect_close_request(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.flush_draft();
                if let Some(id) = ui.preview_timer.borrow_mut().take() {
                    id.remove();
                }
            }
            glib::Propagation::Proceed
        });
        ui
    }

    fn click(self: &Rc<Self>, control: &gtk::Button, call: impl Fn(&Rc<Self>) + 'static) {
        let weak = Rc::downgrade(self);
        control.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                call(&ui);
            }
        });
    }
    fn action(
        self: &Rc<Self>,
        title: &str,
        class: &str,
        call: impl Fn(&Rc<Self>) + 'static,
    ) -> gtk::Button {
        let control = button(title, class);
        self.click(&control, call);
        control
    }
    fn alert(&self, heading: &str, body: &str) {
        let dialog = adw::AlertDialog::new(Some(heading), Some(body));
        dialog.add_response("close", "Cerrar");
        dialog.present(Some(&self.window));
    }
    fn toast(&self, title: &str) {
        self.overlay
            .add_toast(adw::Toast::builder().title(title).timeout(4).build());
    }
    fn confirm(
        &self,
        title: &str,
        body: &str,
        action: &str,
        destructive: bool,
        call: impl Fn() + 'static,
    ) {
        let dialog = adw::AlertDialog::new(Some(title), Some(body));
        dialog.add_response("cancel", "Cancelar");
        dialog.add_response("yes", action);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        if destructive {
            dialog.set_response_appearance("yes", adw::ResponseAppearance::Destructive);
        }
        dialog.connect_response(Some("yes"), move |_, _| call());
        dialog.present(Some(&self.window));
    }

    fn build(self: &Rc<Self>) {
        let shell = adw::ToolbarView::new();
        shell.add_css_class("taller-shell");
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new(
            "LocalPrintCalc",
            "Presupuestos de impresión FDM",
        )));
        let themes = dropdown(&["Sistema", "Claro", "Oscuro"], "Tema de la aplicación");
        themes.set_hexpand(false);
        let style = self
            .store
            .get::<String>("settings", "theme")
            .ok()
            .flatten()
            .unwrap_or_default();
        themes.set_selected(match style.as_str() {
            "Claro" => 1,
            "Oscuro" => 2,
            _ => 0,
        });
        Self::set_theme(&style);
        let weak = Rc::downgrade(self);
        themes.connect_selected_notify(move |drop| {
            let style = choice(drop);
            Self::set_theme(&style);
            let Some(ui) = weak.upgrade() else { return };
            if let Err(e) = ui.store.save("settings", "theme", &style) {
                ui.toast(&e);
            }
        });
        header.pack_end(&themes);
        shell.add_top_bar(&header);

        let workspace = row(0);
        self.overlay.set_child(Some(&workspace));
        shell.set_content(Some(&self.overlay));
        self.window.set_content(Some(&shell));
        let sidebar = column(10, "sidebar");
        sidebar.append(&label("LocalPrintCalc", "brand"));
        sidebar.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        for &(key, title, icon) in PAGES {
            let nav = gtk::Button::new();
            let inner = row(8);
            inner.append(&gtk::Image::from_icon_name(icon));
            inner.append(&label(title, ""));
            nav.set_child(Some(&inner));
            nav.add_css_class("flat");
            self.click(&nav, move |ui| ui.show_page(key));
            sidebar.append(&nav);
            self.navigation.borrow_mut().insert(key, nav);
        }
        workspace.append(&sidebar);
        workspace.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        workspace.append(&self.stack);
        self.stack.add_named(&self.calculator(), Some("calculator"));
        for (&page, pane) in &self.archive {
            self.stack.add_named(&scroll(pane), Some(page));
        }
        self.refresh_profiles();
        self.show_page("calculator");
    }
    fn set_theme(style: &str) {
        adw::StyleManager::default().set_color_scheme(match style {
            "Claro" => adw::ColorScheme::ForceLight,
            "Oscuro" => adw::ColorScheme::ForceDark,
            _ => adw::ColorScheme::Default,
        });
    }
    fn fields(self: &Rc<Self>, keys: &[&str], columns: i32) -> gtk::Grid {
        let grid = grid();
        for (index, &key) in keys.iter().enumerate() {
            let title = FIELDS.iter().find(|f| f.0 == key).unwrap().1;
            let input = &self.entries[key];
            let weak = Rc::downgrade(self);
            input.connect_changed(move |_| {
                if let Some(ui) = weak.upgrade() {
                    ui.changed();
                }
            });
            grid.attach(
                &labelled(title, input),
                index as i32 % columns,
                index as i32 / columns,
                1,
                1,
            );
        }
        grid
    }
    fn calculator(self: &Rc<Self>) -> gtk::Box {
        let root = column(17, "workspace");
        let top = row(12);
        let heading = label("Calculadora de precios", "hero-title");
        heading.set_hexpand(true);
        top.append(&heading);
        top.append(&self.action("Nueva", "flat", |ui| {
            let mut job = Job::default();
            job.set("business", ui.entries["business"].text().to_string());
            ui.load(&job, None);
            ui.schedule_draft();
            ui.toast("Nueva cotización");
        }));
        top.append(
            &self.action("Importar OrcaSlicer", "suggested-action", |ui| {
                ui.pick_import()
            }),
        );
        root.append(&top);
        self.import_status.set_visible(false);
        root.append(&self.import_status);

        let columns = row(14);
        columns.set_vexpand(true);
        let left = column(14, "form-column");
        let left_scroll = scroll(&left);
        left_scroll.set_hexpand(true);
        columns.append(&left_scroll);
        let right = column(14, "summary-column");
        let right_scroll = scroll(&right);
        right_scroll.set_size_request(323, -1);
        columns.append(&right_scroll);
        root.append(&columns);

        let job = card("Pieza y lote");
        job.append(&self.fields(&["piece", "quantity"], 2));
        job.append(&self.fields(&["hours", "minutes", "seconds"], 3));
        job.append(&label(
            "Ingresá el tiempo y el filamento totales del lote.",
            "dim-label",
        ));
        left.append(&job);

        let material = card("Filamentos");
        material.append(&self.spool_box);
        material.append(&self.action("Añadir filamento", "flat", |ui| {
            ui.add_spool(&Filament::default())
        }));
        left.append(&material);

        let machine = card("Impresora y electricidad");
        let profile = row(10);
        profile.append(&self.printers);
        profile.append(&self.action("Guardar perfil", "", |ui| ui.save_printer()));
        machine.append(&profile);
        machine.append(&self.fields(
            &["power", "electricity", "life", "parts", "machine", "risk"],
            2,
        ));
        let weak = Rc::downgrade(self);
        self.printers.connect_selected_notify(move |drop| {
            let Some(ui) = weak.upgrade() else { return };
            if ui.loading.get() || drop.selected() == 0 {
                return;
            }
            match ui.store.get::<Fields>("printer", &choice(drop)) {
                Ok(Some(values)) => {
                    ui.loading.set(true);
                    for &key in PRINTER_FIELDS {
                        ui.entries[key].set_text(values.get(key).map_or("", String::as_str));
                    }
                    ui.loading.set(false);
                    ui.changed();
                }
                Err(e) => ui.toast(&e),
                _ => {}
            }
        });
        left.append(&machine);
        let extras = card("Servicios e insumos");
        extras.append(&self.fields(
            &[
                "labor",
                "design",
                "finish",
                "pack",
                "extras",
                "extras_markup",
                "shipping",
            ],
            2,
        ));
        left.append(&extras);
        let client = card("Datos del presupuesto");
        client.append(&self.fields(
            &[
                "business",
                "customer",
                "customer_phone",
                "customer_address",
                "validity",
                "delivery",
            ],
            2,
        ));
        client.append(&self.fields(&["notes"], 1));
        left.append(&client);

        let margin = card("Multiplicador de venta");
        let factors = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .max_children_per_line(3)
            .min_children_per_line(3)
            .column_spacing(4)
            .row_spacing(4)
            .build();
        for option in ["2", "2.5", "3", "3.5", "4", "5"] {
            let control = self.action(&format!("×{}", option.replace('.', ",")), "", move |ui| {
                ui.entries["factor"].set_text(option)
            });
            factors.append(&control);
            self.factors.borrow_mut().push((option, control));
        }
        margin.append(&factors);
        margin.append(&self.fields(&["factor"], 1));
        let explanation = gtk::Expander::new(Some("Cómo se calcula"));
        let details = label(
            "El recargo por fallos se aplica al filamento, la luz y la máquina. El multiplicador se aplica a ese subtotal y a los servicios y el embalaje. Los insumos tienen su propio recargo y el envío se suma al costo indicado.",
            "dim-label",
        );
        details.set_max_width_chars(31);
        explanation.set_child(Some(&details));
        margin.append(&explanation);
        right.append(&margin);

        let summary = card("Resumen del lote");
        let lines = column(1, "");
        for line in &self.costs {
            lines.append(&line.row);
        }
        summary.append(&lines);
        let total = column(4, "summary-total");
        total.append(&label("Total a cobrar", "heading"));
        self.price.set_wrap(false);
        self.price.set_ellipsize(pango::EllipsizeMode::End);
        total.append(&self.price);
        total.append(&self.unit);
        summary.append(&total);
        self.error.set_max_width_chars(32);
        summary.append(&self.error);
        self.click(&self.save, |ui| ui.save_quote());
        self.click(&self.export, |ui| ui.export_current());
        self.click(&self.product, |ui| ui.save_product());
        for control in [&self.save, &self.export, &self.product] {
            summary.append(control);
        }
        right.append(&summary);
        root
    }

    fn refresh_profiles(&self) {
        let was_loading = self.loading.replace(true);
        match self.store.names("printer") {
            Ok(names) => set_options(&self.printers, "Elegir perfil", &names),
            Err(error) => self.toast(&error),
        }
        match self.store.names("material") {
            Ok(names) => {
                for spool in self.spools.borrow().iter() {
                    set_options(&spool.profile, "Elegir material", &names);
                }
                self.materials.replace(names);
            }
            Err(error) => self.toast(&error),
        }
        self.loading.set(was_loading);
    }
    fn add_spool(self: &Rc<Self>, data: &Filament) {
        let spool = Spool {
            pane: column(5, ""),
            profile: dropdown(&["Elegir material"], "Perfil de filamento"),
            name: entry(&data.name, 80, 6),
            grams: entry(&data.grams, 80, 6),
            rate: entry(&data.rate, 80, 6),
        };
        set_options(&spool.profile, "Elegir material", &self.materials.borrow());
        let controls = row(6);
        controls.append(&spool.profile);
        let weak = Rc::downgrade(self);
        let name = spool.name.downgrade();
        let rate = spool.rate.downgrade();
        spool.profile.connect_selected_notify(move |drop| {
            let (Some(ui), Some(name), Some(rate)) =
                (weak.upgrade(), name.upgrade(), rate.upgrade())
            else {
                return;
            };
            if ui.loading.get() || drop.selected() == 0 {
                return;
            }
            match ui.store.get::<Fields>("material", &choice(drop)) {
                Ok(Some(data)) => {
                    ui.loading.set(true);
                    name.set_text(&choice(drop));
                    rate.set_text(data.get("rate").map_or("", String::as_str));
                    ui.loading.set(false);
                    ui.changed();
                }
                Err(e) => ui.toast(&e),
                _ => {}
            }
        });
        let pane = spool.pane.downgrade();
        controls.append(&self.action("Guardar material", "", move |ui| {
            if let Some(pane) = pane.upgrade() {
                let data = ui
                    .spools
                    .borrow()
                    .iter()
                    .find(|s| s.pane == pane)
                    .map(Spool::data);
                if let Some(data) = data {
                    ui.save_material(data);
                }
            }
        }));
        let remove = gtk::Button::from_icon_name("list-remove-symbolic");
        remove.set_tooltip_text(Some("Quitar filamento"));
        let pane = spool.pane.downgrade();
        self.click(&remove, move |ui| {
            if let Some(pane) = pane.upgrade() {
                ui.remove_spool(&pane);
            }
        });
        controls.append(&remove);
        spool.pane.append(&controls);
        let grid = grid();
        for (index, (title, input)) in [
            ("Material o color", &spool.name),
            ("Gramos", &spool.grams),
            ("AR$/kg", &spool.rate),
        ]
        .iter()
        .enumerate()
        {
            if index > 0 {
                input.set_input_purpose(gtk::InputPurpose::Number);
            }
            let weak = Rc::downgrade(self);
            input.connect_changed(move |_| {
                if let Some(ui) = weak.upgrade() {
                    ui.changed();
                }
            });
            grid.attach(&labelled(title, *input), index as i32, 0, 1, 1);
        }
        spool.pane.append(&grid);
        self.spool_box.append(&spool.pane);
        self.spools.borrow_mut().push(spool);
        self.changed();
    }
    fn remove_spool(self: &Rc<Self>, pane: &gtk::Box) {
        let last = if self.spools.borrow().len() == 1 {
            self.spools.borrow().first().cloned()
        } else {
            None
        };
        if let Some(spool) = last {
            self.loading.set(true);
            for input in [spool.name, spool.grams, spool.rate] {
                input.set_text("");
            }
            spool.profile.set_selected(0);
            self.loading.set(false);
        } else {
            self.spools.borrow_mut().retain(|spool| spool.pane != *pane);
            self.spool_box.remove(pane);
        }
        self.changed();
    }
    pub(crate) fn snapshot(&self) -> Job {
        Job {
            values: self
                .entries
                .iter()
                .map(|(&key, entry)| (key.into(), entry.text().trim().into()))
                .collect(),
            filaments: self.spools.borrow().iter().map(Spool::data).collect(),
            imported: self.import_status.text().to_string(),
            commercial: None,
        }
    }
    pub(crate) fn load(self: &Rc<Self>, data: &Job, saved: Option<Reference>) {
        self.loading.set(true);
        for (&key, entry) in &self.entries {
            entry.set_text(data.value(key));
        }
        clear(&self.spool_box);
        self.spools.borrow_mut().clear();
        if data.filaments.is_empty() {
            self.add_spool(&Filament::default());
        }
        for spool in &data.filaments {
            self.add_spool(spool);
        }
        self.printers.set_selected(0);
        self.import_status.set_text(&data.imported);
        self.import_status.set_visible(!data.imported.is_empty());
        self.saved.replace(saved);
        self.loading.set(false);
        self.update();
    }
    fn changed(self: &Rc<Self>) {
        if self.loading.get() {
            return;
        }
        self.saved.replace(None);
        self.update();
        self.schedule_draft();
    }
    fn schedule_draft(self: &Rc<Self>) {
        self.draft_dirty.set(true);
        if let Some(id) = self.draft_timer.borrow_mut().take() {
            id.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(Duration::from_millis(350), move || {
            if let Some(ui) = weak.upgrade() {
                ui.draft_timer.borrow_mut().take();
                ui.flush_draft();
            }
        });
        self.draft_timer.replace(Some(id));
    }
    fn flush_draft(&self) {
        if let Some(id) = self.draft_timer.borrow_mut().take() {
            id.remove();
        }
        if !self.draft_dirty.get() {
            return;
        }
        let draft = Draft {
            data: self.snapshot(),
            saved: self.saved.borrow().clone(),
        };
        match self.store.save("settings", "draft", &draft) {
            Ok(()) => self.draft_dirty.set(false),
            Err(e) => self.toast(&format!("No se pudo guardar el borrador. {e}")),
        }
    }
    fn update(&self) {
        let job = self.snapshot();
        for (option, button) in self.factors.borrow().iter() {
            let active = number(job.value("factor")).ok() == number(option).ok();
            if active {
                button.add_css_class("suggested-action");
            } else {
                button.remove_css_class("suggested-action");
            }
        }
        let valid = match calculate(&job) {
            Ok(results) => {
                for (index, (line, (_, value))) in self.costs.iter().zip(results.lines).enumerate()
                {
                    line.row
                        .set_visible([0, 1, 2, 4].contains(&index) || !value.is_zero());
                    line.amount.set_text(&money(value));
                }
                for (line, value) in self.costs[11..].iter().zip([results.cost, results.profit]) {
                    line.row.set_visible(true);
                    line.amount.set_text(&money(value));
                }
                self.price.set_text(&money(results.price));
                self.unit
                    .set_text(&format!("{} por unidad · aprox.", money(results.unit)));
                self.error.set_visible(false);
                true
            }
            Err(error) => {
                for line in &self.costs {
                    line.row.set_visible(false);
                }
                self.price.set_text("—");
                self.unit.set_text("");
                self.error.set_text(&error);
                self.error.set_visible(true);
                false
            }
        };
        for button in [&self.save, &self.export, &self.product] {
            button.set_sensitive(valid);
        }
    }

    fn named_record<T: Serialize + Clone + 'static>(
        self: &Rc<Self>,
        kind: &'static str,
        title: &str,
        initial: &str,
        data: T,
    ) {
        let dialog = adw::AlertDialog::new(Some(title), None);
        let input = entry(initial, 80, 16);
        input.set_placeholder_text(Some("Nombre"));
        dialog.set_extra_child(Some(&input));
        dialog.add_response("cancel", "Cancelar");
        dialog.add_response("save", "Guardar");
        dialog.set_default_response(Some("save"));
        dialog.set_response_enabled("save", !initial.trim().is_empty());
        let dialog_ref = dialog.downgrade();
        input.connect_changed(move |field| {
            if let Some(dialog) = dialog_ref.upgrade() {
                dialog.set_response_enabled("save", !field.text().trim().is_empty());
            }
        });
        let weak = Rc::downgrade(self);
        dialog.connect_response(Some("save"), move |_, _| {
            let Some(ui) = weak.upgrade() else { return };
            let name = input.text().trim().to_string();
            let already = match ui.store.names(kind) {
                Ok(names) => names.contains(&name),
                Err(error) => {
                    ui.alert("No se pudo guardar", &error);
                    return;
                }
            };
            let data = data.clone();
            let name_for_save = name.clone();
            let weak = Rc::downgrade(&ui);
            let save = move || {
                let Some(ui) = weak.upgrade() else { return };
                match ui.store.save(kind, &name_for_save, &data) {
                    Ok(()) => {
                        if kind != "product" {
                            ui.refresh_profiles();
                        }
                        ui.toast(&format!("{name_for_save} guardado"));
                    }
                    Err(e) => ui.alert("No se pudo guardar", &e),
                }
            };
            if already {
                ui.confirm(
                    "Actualizar registro",
                    &format!("Ya existe «{name}»."),
                    "Actualizar",
                    false,
                    save,
                );
            } else {
                save();
            }
        });
        dialog.present(Some(&self.window));
    }
    fn save_printer(self: &Rc<Self>) {
        let data: Fields = PRINTER_FIELDS
            .iter()
            .map(|&key| (key.into(), self.entries[key].text().trim().into()))
            .collect();
        let amounts: Fallible<Vec<_>> = PRINTER_FIELDS
            .iter()
            .map(|&key| number(&data[key]))
            .collect();
        match amounts {
            Err(error) => self.alert("Revisá el perfil", &error),
            Ok(values) if values[1].is_zero() && (!values[2].is_zero() || !values[3].is_zero()) => {
                self.alert(
                    "Revisá el perfil",
                    "Ingresá la vida útil de la impresora en horas.",
                )
            }
            Ok(_) => {
                let name = if self.printers.selected() > 0 {
                    choice(&self.printers)
                } else {
                    String::new()
                };
                self.named_record("printer", "Guardar impresora", &name, data);
            }
        }
    }
    fn save_material(self: &Rc<Self>, filament: Filament) {
        if filament.rate.is_empty() {
            self.alert("Revisá el material", "Ingresá el precio por kilogramo.");
        } else if let Err(e) = number(&filament.rate) {
            self.alert("Revisá el material", &e);
        } else {
            self.named_record(
                "material",
                "Guardar material",
                &filament.name,
                Fields::from([("rate".into(), filament.rate)]),
            );
        }
    }
    fn prepared(&self) -> Fallible<(Job, Commercial)> {
        let mut job = self.snapshot();
        let total = job.validate()?;
        Ok((job, total.commercial()))
    }
    fn ensure_saved(self: &Rc<Self>, job: &Job, result: &Commercial) -> Fallible<Reference> {
        if let Some(reference) = self.saved.borrow().clone() {
            return Ok(reference);
        }
        let reference = self.store.quote(job, result.clone())?;
        self.saved.replace(Some(reference.clone()));
        self.schedule_draft();
        Ok(reference)
    }
    fn save_quote(self: &Rc<Self>) {
        let outcome = self
            .prepared()
            .and_then(|(job, result)| self.ensure_saved(&job, &result));
        match outcome {
            Ok((id, _)) => self.toast(&format!("Presupuesto P-{id:04} guardado")),
            Err(error) => self.alert("No se pudo guardar", &error),
        }
    }
    fn save_product(self: &Rc<Self>) {
        match self.prepared() {
            Ok((mut job, _)) => {
                for key in [
                    "customer",
                    "customer_phone",
                    "customer_address",
                    "delivery",
                    "notes",
                ] {
                    job.set(key, "");
                }
                let name = job.value("piece").to_string();
                self.named_record("product", "Guardar producto", &name, job);
            }
            Err(e) => self.alert("Revisá la pieza", &e),
        }
    }
    fn export_current(self: &Rc<Self>) {
        match self.prepared() {
            Ok((job, result)) => self.export_dialog(job, result, self.saved.borrow().clone(), true),
            Err(e) => self.alert("Revisá el presupuesto", &e),
        }
    }
    fn export_dialog(
        self: &Rc<Self>,
        job: Job,
        result: Commercial,
        reference: Option<Reference>,
        current: bool,
    ) {
        let dialog = gtk::FileDialog::builder()
            .title("Exportar presupuesto en PDF")
            .modal(true)
            .initial_name(format!(
                "Presupuesto - {}.pdf",
                pdf::filename(job.value("piece"))
            ))
            .build();
        let source = self.snapshot();
        let weak = Rc::downgrade(self);
        dialog.save(
            Some(&self.window),
            gio::Cancellable::NONE,
            move |response| {
                let Some(ui) = weak.upgrade() else { return };
                let file = match response {
                    Ok(file) => file,
                    Err(e) if dismissed(&e) => return,
                    Err(e) => {
                        ui.alert("No se pudo exportar", e.message());
                        return;
                    }
                };
                let export = || -> Fallible<()> {
                    if !file.basename().is_some_and(|path| {
                        path.extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
                    }) {
                        return Err("Usá la extensión .pdf en el nombre del archivo.".into());
                    }
                    let (id, day) = match reference {
                        Some(reference) => reference,
                        None if current && ui.snapshot() == source => {
                            ui.ensure_saved(&job, &result)?
                        }
                        None => ui.store.quote(&job, result.clone())?,
                    };
                    let content = pdf::export(&job, &result, &day, id, &ui.pdf_settings.borrow())?;
                    file.replace_contents(
                        &content,
                        None,
                        false,
                        gio::FileCreateFlags::NONE,
                        gio::Cancellable::NONE,
                    )
                    .map_err(err)?;
                    Ok(())
                };
                match export() {
                    Ok(()) => ui.toast("Presupuesto exportado en PDF"),
                    Err(e) => ui.alert("No se pudo exportar", &e),
                }
            },
        );
    }

    fn pick_import(self: &Rc<Self>) {
        if self.busy.get() {
            return;
        }
        let dialog = file_dialog(
            "Abrir archivo laminado de OrcaSlicer",
            "Archivos laminados (.gcode, .gcode.3mf)",
            &["*.gcode", "*.3mf", "*.GCODE", "*.3MF"],
            &[],
        );
        let weak = Rc::downgrade(self);
        dialog.open(
            Some(&self.window),
            gio::Cancellable::NONE,
            move |response| {
                let Some(ui) = weak.upgrade() else { return };
                let path = match response {
                    Ok(file) => file.path(),
                    Err(e) if dismissed(&e) => return,
                    Err(e) => {
                        ui.alert("No se pudo abrir", e.message());
                        return;
                    }
                };
                let Some(path) = path else {
                    ui.alert(
                        "Elegí un archivo local",
                        "Guardá el archivo en tu computadora y volvé a abrirlo.",
                    );
                    return;
                };
                if ui.busy.replace(true) {
                    return;
                }
                ui.toast("Leyendo las estimaciones de OrcaSlicer");
                let (tx, rx) = mpsc::channel();
                let target = path.clone();
                if let Err(error) =
                    thread::Builder::new()
                        .name("orcaslicer".into())
                        .spawn(move || {
                            let _ = tx.send(orca::read(&target));
                        })
                {
                    ui.busy.set(false);
                    ui.alert("No se pudo importar", &error.to_string());
                    return;
                }
                let weak = Rc::downgrade(&ui);
                glib::timeout_add_local(Duration::from_millis(50), move || {
                    let Some(ui) = weak.upgrade() else {
                        return glib::ControlFlow::Break;
                    };
                    match rx.try_recv() {
                        Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                        Ok(outcome) => ui.finish_import(&path, outcome),
                        Err(_) => ui.finish_import(
                            &path,
                            Err("La lectura terminó antes de obtener las estimaciones.".into()),
                        ),
                    }
                    glib::ControlFlow::Break
                });
            },
        );
    }
    fn finish_import(self: &Rc<Self>, path: &Path, outcome: Fallible<Plates>) {
        self.busy.set(false);
        let mut plates = match outcome {
            Ok(plates) => plates,
            Err(e) => {
                self.alert("No se pudo importar", &e);
                return;
            }
        };
        if plates.len() == 1 {
            let (plate, estimate) = plates.remove(0);
            self.confirm_import(path.to_path_buf(), plate, estimate);
            return;
        }
        let names: Vec<_> = plates.iter().map(|(name, _)| name.as_str()).collect();
        let picker = dropdown(&names, "Placa laminada");
        let dialog = adw::AlertDialog::new(Some("Elegí una placa"), Some(&file_name(path)));
        dialog.set_extra_child(Some(&picker));
        dialog.add_response("cancel", "Cancelar");
        dialog.add_response("import", "Continuar");
        dialog.set_default_response(Some("import"));
        let weak = Rc::downgrade(self);
        let path = path.to_path_buf();
        dialog.connect_response(Some("import"), move |_, _| {
            if let (Some(ui), Some((plate, estimate))) =
                (weak.upgrade(), plates.get(picker.selected() as usize))
            {
                ui.confirm_import(path.clone(), plate.clone(), estimate.clone());
            }
        });
        dialog.present(Some(&self.window));
    }
    fn confirm_import(self: &Rc<Self>, path: PathBuf, plate: String, estimate: Estimate) {
        let data = self.snapshot();
        let replace = ["hours", "minutes", "seconds"]
            .iter()
            .any(|k| !["", "0"].contains(&data.value(k)))
            || data.filaments.iter().any(|f| !f.grams.is_empty());
        let weak = Rc::downgrade(self);
        let apply = move || {
            if let Some(ui) = weak.upgrade() {
                ui.apply_import(&path, &plate, &estimate);
            }
        };
        if replace {
            self.confirm("Reemplazar datos de impresión",
                "Se cargarán el tiempo y los pesos del archivo. Revisá los precios de los filamentos antes de cotizar.",
                "Importar",false,apply);
        } else {
            apply();
        }
    }
    pub(crate) fn apply_import(self: &Rc<Self>, path: &Path, plate: &str, estimate: &Estimate) {
        let name = file_name(path);
        let stem = if name.to_lowercase().ends_with(".gcode.3mf") {
            &name[..name.len() - 10]
        } else {
            path.file_stem().and_then(|s| s.to_str()).unwrap_or(&name)
        };
        let mut job = self.snapshot();
        for (key, value) in [
            ("hours", estimate.seconds / 3600),
            ("minutes", estimate.seconds % 3600 / 60),
            ("seconds", estimate.seconds % 60),
        ] {
            job.set(key, value.to_string());
        }
        if job.value("piece").is_empty() {
            job.set("piece", stem);
        }
        let existing = if job.filaments.len() == 1 && estimate.weights.len() == 1 {
            job.filaments[0].clone()
        } else {
            Filament::default()
        };
        job.filaments = estimate
            .weights
            .iter()
            .map(|(id, weight)| Filament {
                name: if existing.name.is_empty() {
                    format!("Filamento {id}")
                } else {
                    existing.name.clone()
                },
                grams: weight.to_string(),
                rate: existing.rate.clone(),
            })
            .collect();
        job.imported = if plate == "Archivo" {
            format!("OrcaSlicer · {name}")
        } else {
            format!("OrcaSlicer · {name} · {plate}")
        };
        self.load(&job, None);
        self.schedule_draft();
        self.show_page("calculator");
        self.toast("Importado. Revisá el precio por kg y las unidades del lote.");
    }

    pub(crate) fn show_page(self: &Rc<Self>, name: &'static str) {
        if name == "template" {
            self.template.get_or_init(|| {
                let page = TemplatePage::new(self, &self.pdf_settings.borrow());
                self.stack.add_named(&page.root, Some("template"));
                page
            });
            self.schedule_preview();
        } else if self.archive.contains_key(name) {
            self.refresh_archive(name);
        }
        self.stack.set_visible_child_name(name);
        if let Some(page) = self.template.get().filter(|_| name != "template") {
            page.picture.set_paintable(gdk::Paintable::NONE);
        }
        for (&key, control) in self.navigation.borrow().iter() {
            if name == key {
                control.remove_css_class("flat");
                control.add_css_class("nav-selected");
            } else {
                control.remove_css_class("nav-selected");
                control.add_css_class("flat");
            }
        }
    }
    fn empty_list(&self, root: &gtk::Box, message: &str) {
        root.append(&label(message, "dim-label"));
    }
    fn archive_item(&self, title: &str, subtitle: &str, actions: &[gtk::Button]) -> gtk::Box {
        let item = row(8);
        item.add_css_class("card");
        item.add_css_class("archive-item");
        let description = column(4, "");
        description.set_hexpand(true);
        description.append(&label(title, "heading"));
        description.append(&label(subtitle, "dim-label"));
        item.append(&description);
        for button in actions {
            button.set_valign(gtk::Align::Center);
            item.append(button);
        }
        item
    }
    fn refresh_archive(self: &Rc<Self>, page: &'static str) {
        let root = &self.archive[page];
        clear(root);
        match page {
            "history" => {
                root.append(&label("Presupuestos guardados", "hero-title"));
                let jobs = match self.store.history() {
                    Ok(jobs) => jobs,
                    Err(e) => {
                        self.empty_list(root, &e);
                        return;
                    }
                };
                if jobs.is_empty() {
                    self.empty_list(
                        root,
                        "Los presupuestos que guardes o exportes aparecerán acá.",
                    );
                }
                for (reference, job) in jobs {
                    let amount = job
                        .commercial
                        .clone()
                        .map(Ok)
                        .unwrap_or_else(|| calculate(&job).map(|r| r.commercial()));
                    let price = amount
                        .as_ref()
                        .ok()
                        .and_then(|r| r.amounts().ok())
                        .map_or_else(
                            || "Importe no disponible".into(),
                            |(price, _, _)| money(price),
                        );
                    let (id, day) = &reference;
                    let subtitle = format!("P-{id:04} · {day} · {price}");
                    let key = *id;
                    let job = Rc::new(job);
                    let reference = Rc::new(reference);
                    let open = {
                        let (job, reference) = (job.clone(), reference.clone());
                        self.action("Abrir", "flat", move |ui| {
                            ui.open_record(&job, Some((*reference).clone()))
                        })
                    };
                    let export = {
                        let (job, reference) = (job.clone(), reference.clone());
                        self.action("PDF", "flat", move |ui| match &amount {
                            Ok(amount) => ui.export_dialog(
                                (*job).clone(),
                                amount.clone(),
                                Some((*reference).clone()),
                                false,
                            ),
                            Err(e) => ui.alert("No se pudo exportar", e),
                        })
                    };
                    let delete = self.action("Eliminar", "flat", move |ui| {
                        ui.remove_record("quote", key.to_string(), page)
                    });
                    root.append(&self.archive_item(
                        job.value("piece"),
                        &subtitle,
                        &[open, export, delete],
                    ));
                }
            }
            "products" => {
                root.append(&label("Productos guardados", "hero-title"));
                let products = match self.store.list::<Job>("product") {
                    Ok(rows) => rows,
                    Err(e) => {
                        self.empty_list(root, &e);
                        return;
                    }
                };
                if products.is_empty() {
                    self.empty_list(
                        root,
                        "Guardá una pieza como producto para volver a cotizarla.",
                    );
                }
                for (name, job) in products {
                    let subtitle = calculate(&job).map_or_else(
                        |e| e,
                        |r| format!("{} unidades · {} por lote", r.quantity, money(r.price)),
                    );
                    let key = name.clone();
                    let open = self.action("Cotizar", "flat", move |ui| ui.open_record(&job, None));
                    let delete = self.action("Eliminar", "flat", move |ui| {
                        ui.remove_record("product", key.clone(), page)
                    });
                    root.append(&self.archive_item(&name, &subtitle, &[open, delete]));
                }
            }
            _ => {
                root.append(&label("Perfiles", "hero-title"));
                for (kind, heading) in [("printer", "Impresoras"), ("material", "Materiales")] {
                    root.append(&label(heading, "section-title"));
                    let records = match self.store.list::<Fields>(kind) {
                        Ok(rows) => rows,
                        Err(e) => {
                            self.empty_list(root, &e);
                            continue;
                        }
                    };
                    if records.is_empty() {
                        self.empty_list(root, "Podés crear un perfil desde la calculadora.");
                    }
                    for (name, data) in records {
                        let val = |s| {
                            data.get(s)
                                .map(String::as_str)
                                .filter(|s| !s.is_empty())
                                .unwrap_or("0")
                        };
                        let subtitle = if kind == "printer" {
                            format!("{} W · {} h de vida útil", val("power"), val("life"))
                        } else {
                            number(val("rate")).map_or_else(|e| e, |v| format!("{} / kg", money(v)))
                        };
                        let key = name.clone();
                        let delete = self.action("Eliminar", "flat", move |ui| {
                            ui.remove_record(kind, key.clone(), page)
                        });
                        root.append(&self.archive_item(&name, &subtitle, &[delete]));
                    }
                }
            }
        }
    }
    fn open_record(self: &Rc<Self>, job: &Job, saved: Option<Reference>) {
        self.load(job, saved);
        self.schedule_draft();
        self.show_page("calculator");
    }
    fn remove_record(self: &Rc<Self>, kind: &'static str, key: String, page: &'static str) {
        let weak = Rc::downgrade(self);
        self.confirm(
            "Eliminar registro",
            "El registro se borrará de esta computadora.",
            "Eliminar",
            true,
            move || {
                let Some(ui) = weak.upgrade() else { return };
                let outcome = if kind == "quote" {
                    key.parse::<i64>().map_err(err).and_then(|id| {
                        ui.store.remove_quote(id)?;
                        if ui.saved.borrow().as_ref().is_some_and(|r| r.0 == id) {
                            ui.saved.replace(None);
                            ui.schedule_draft();
                        }
                        Ok(())
                    })
                } else {
                    ui.store.remove(kind, &key)
                };
                match outcome {
                    Ok(()) => {
                        ui.refresh_profiles();
                        ui.refresh_archive(page);
                    }
                    Err(e) => ui.alert("No se pudo eliminar", &e),
                }
            },
        );
    }

    fn template_changed(self: &Rc<Self>) {
        if let Some(page) = self.template.get() {
            page.save
                .set_sensitive(page.values() != *self.pdf_settings.borrow());
            self.schedule_preview();
        }
    }
    fn schedule_preview(self: &Rc<Self>) {
        if let Some(id) = self.preview_timer.borrow_mut().take() {
            id.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(Duration::from_millis(160), move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.preview_timer.borrow_mut().take();
            if ui.stack.visible_child_name().as_deref() == Some("template") {
                ui.refresh_preview();
            }
        });
        self.preview_timer.replace(Some(id));
    }
    fn refresh_preview(&self) {
        let Some(page) = self.template.get() else {
            return;
        };
        let mut job = self.snapshot();
        let current = calculate(&job)
            .ok()
            .filter(|r| !r.price.is_zero() && !job.value("piece").is_empty());
        let (commercial, caption) = if let Some(total) = current {
            (
                total.commercial(),
                "Vista previa con los datos de tu presupuesto actual.",
            )
        } else {
            job.set("piece", "Soporte de escritorio en PLA");
            job.set("customer", "Cliente de ejemplo");
            for key in ["customer_phone", "customer_address", "delivery", "notes"] {
                job.set(key, "");
            }
            (
                Commercial {
                    quantity: "2".into(),
                    unit: "8500".into(),
                    price: "17000".into(),
                },
                "Datos de ejemplo. El PDF final usa los datos de cada presupuesto.",
            )
        };
        let (reference, day) = self.saved.borrow().as_ref().map_or_else(
            || ("VISTA PREVIA".into(), today()),
            |(id, day)| (format!("P-{id:04}"), day.clone()),
        );
        match pdf::preview(&job, &commercial, &day, &reference, &page.values()) {
            Ok(texture) => {
                page.caption.set_text(caption);
                page.picture.set_paintable(Some(&texture));
            }
            Err(e) => {
                page.picture.set_paintable(gdk::Paintable::NONE);
                page.caption
                    .set_text(&format!("No se pudo generar la vista previa. {e}"));
            }
        }
    }
    fn save_template(&self) {
        let Some(page) = self.template.get() else {
            return;
        };
        let data = page.values();
        match self.store.save("settings", "pdf", &data) {
            Ok(()) => {
                self.pdf_settings.replace(data);
                page.save.set_sensitive(false);
                self.toast("Plantilla PDF guardada. Se aplicará a las próximas exportaciones.");
            }
            Err(e) => self.alert("No se pudo guardar la plantilla", &e),
        }
    }
    fn set_logo(self: &Rc<Self>, encoded: String) {
        let Some(page) = self.template.get() else {
            return;
        };
        page.remove.set_sensitive(!encoded.is_empty());
        page.status.set_text(if encoded.is_empty() {
            "PNG o JPG"
        } else {
            "Logo cargado"
        });
        page.logo.replace(encoded);
        self.template_changed();
    }
    fn pick_logo(self: &Rc<Self>) {
        let dialog = file_dialog(
            "Elegir logo PNG o JPG",
            "Imágenes PNG y JPEG",
            &[],
            &["image/png", "image/jpeg"],
        );
        let weak = Rc::downgrade(self);
        dialog.open(Some(&self.window), gio::Cancellable::NONE, move |result| {
            let Some(ui) = weak.upgrade() else { return };
            let outcome = match result {
                Ok(file) => file
                    .path()
                    .ok_or("Elegí una imagen guardada en la computadora.".into())
                    .and_then(|p| read_logo(&p)),
                Err(e) if dismissed(&e) => return,
                Err(e) => Err(e.message().into()),
            };
            match outcome {
                Ok(encoded) => ui.set_logo(encoded),
                Err(e) => ui.alert("No se pudo cargar el logo", &e),
            }
        });
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}
fn read_logo(path: &Path) -> Fallible<String> {
    const LIMIT: u64 = 12 * 1024 * 1024;
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(err)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() as u64 > LIMIT {
        return Err("El logo debe pesar hasta 12 MiB.".into());
    }
    let kind = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "jpeg"
    } else {
        return Err("Elegí un archivo PNG o JPG válido.".into());
    };
    let loader = gdk_pixbuf::PixbufLoader::with_type(kind).map_err(err)?;
    loader.connect_size_prepared(|loader, w, h| {
        let scale = (800. / f64::from(w.max(h))).min(1.);
        loader.set_size(
            (f64::from(w) * scale).round().max(1.) as i32,
            (f64::from(h) * scale).round().max(1.) as i32,
        );
    });
    let written = loader.write(&bytes).map_err(err);
    let closed = loader.close().map_err(err);
    written?;
    closed?;
    let png = loader
        .pixbuf()
        .ok_or("El archivo no contiene una imagen válida.")?
        .save_to_bufferv("png", &[])
        .map_err(err)?;
    Ok(STANDARD.encode(png))
}

struct TemplatePage {
    root: gtk::Box,
    title: gtk::Entry,
    business: gtk::Entry,
    tagline: gtk::Entry,
    delivery: gtk::Entry,
    conditions: gtk::TextBuffer,
    payment: gtk::TextBuffer,
    contact: gtk::TextBuffer,
    palette: gtk::DropDown,
    logo: RefCell<String>,
    status: gtk::Label,
    remove: gtk::Button,
    save: gtk::Button,
    picture: gtk::Picture,
    caption: gtk::Label,
}
impl TemplatePage {
    fn new(ui: &Rc<Ui>, settings: &Template) -> Self {
        let root = column(15, "workspace");
        let header = row(12);
        let title = label("Personalizar PDF", "hero-title");
        title.set_hexpand(true);
        header.append(&title);
        let save = ui.action("Guardar plantilla", "suggested-action", |ui| {
            ui.save_template()
        });
        save.set_sensitive(false);
        header.append(&save);
        root.append(&header);

        let columns = row(16);
        columns.set_vexpand(true);
        root.append(&columns);
        let controls = column(14, "form-column");
        let left = scroll(&controls);
        left.set_size_request(310, -1);
        columns.append(&left);

        let identity = card("Identidad del taller");
        let title = Self::single(ui, &identity, "Título del documento", &settings.title, 44);
        let business = Self::single(ui, &identity, "Nombre comercial", &settings.business, 60);
        let tagline = Self::single(ui, &identity, "Subtítulo", &settings.tagline, 70);
        let palette = dropdown(PALETTES, "Color del documento");
        palette.set_selected(
            PALETTES
                .iter()
                .position(|&p| p == settings.palette)
                .unwrap_or(0) as u32,
        );
        let weak = Rc::downgrade(ui);
        palette.connect_selected_notify(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.template_changed();
            }
        });
        identity.append(&labelled("Color del documento", &palette));
        let commands = row(6);
        commands.append(&ui.action("Cargar logo", "", |ui| ui.pick_logo()));
        let remove = ui.action("Quitar", "flat", |ui| ui.set_logo(String::new()));
        remove.set_sensitive(!settings.logo.is_empty());
        commands.append(&remove);
        identity.append(&commands);
        let status = label(
            if settings.logo.is_empty() {
                "PNG o JPG"
            } else {
                "Logo cargado"
            },
            "dim-label",
        );
        identity.append(&status);
        controls.append(&identity);

        let terms = card("Condiciones del presupuesto");
        let delivery = Self::single(
            ui,
            &terms,
            "Plazo de entrega habitual",
            &settings.delivery,
            105,
        );
        let conditions = Self::multi(
            ui,
            &terms,
            "Forma de pago y condiciones",
            &settings.conditions,
        );
        controls.append(&terms);
        let footer = card("Pie del documento");
        let payment = Self::multi(ui, &footer, "Información para el pago", &settings.payment);
        let contact = Self::multi(ui, &footer, "Datos de contacto", &settings.contact);
        controls.append(&footer);

        let preview = card("Vista previa A4");
        preview.set_hexpand(true);
        let caption = label("", "dim-label");
        preview.append(&caption);
        let picture = gtk::Picture::builder()
            .can_shrink(true)
            .content_fit(gtk::ContentFit::Contain)
            .hexpand(true)
            .vexpand(true)
            .alternative_text("Vista previa del presupuesto")
            .build();
        picture.add_css_class("pdf-preview");
        preview.append(&picture);
        columns.append(&preview);
        Self {
            root,
            title,
            business,
            tagline,
            delivery,
            conditions,
            payment,
            contact,
            palette,
            logo: RefCell::new(settings.logo.clone()),
            status,
            remove,
            save,
            picture,
            caption,
        }
    }
    fn single(ui: &Rc<Ui>, parent: &gtk::Box, title: &str, text: &str, limit: i32) -> gtk::Entry {
        let input = entry(text, limit, 15);
        let weak = Rc::downgrade(ui);
        input.connect_changed(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.template_changed();
            }
        });
        parent.append(&labelled(title, &input));
        input
    }
    fn multi(ui: &Rc<Ui>, parent: &gtk::Box, title: &str, text: &str) -> gtk::TextBuffer {
        let input = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(7)
            .bottom_margin(7)
            .left_margin(8)
            .right_margin(8)
            .build();
        let buffer = input.buffer();
        buffer.set_text(text);
        let weak = Rc::downgrade(ui);
        buffer.connect_changed(move |buf| {
            if buf.char_count() > 220 {
                buf.delete(&mut buf.iter_at_offset(220), &mut buf.end_iter());
                return;
            }
            if let Some(ui) = weak.upgrade() {
                ui.template_changed();
            }
        });
        let field = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_height(74)
            .has_frame(true)
            .child(&input)
            .build();
        input.update_property(&[gtk::accessible::Property::Label(title)]);
        parent.append(&labelled(title, &field));
        buffer
    }
    fn values(&self) -> Template {
        let multi =
            |v: &gtk::TextBuffer| v.text(&v.start_iter(), &v.end_iter(), false).trim().into();
        Template {
            title: self.title.text().trim().into(),
            business: self.business.text().trim().into(),
            tagline: self.tagline.text().trim().into(),
            delivery: self.delivery.text().trim().into(),
            conditions: multi(&self.conditions),
            payment: multi(&self.payment),
            contact: multi(&self.contact),
            palette: choice(&self.palette),
            logo: self.logo.borrow().clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requiere GTK, una pantalla de pruebas y la base de la versión anterior"]
    fn desktop_workflow_on_legacy_data() {
        adw::init().unwrap();
        let app = adw::Application::builder()
            .application_id("ar.taller3d.CompatTest")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let root = PathBuf::from(std::env::var_os("LOCALPRINTCALC_FIXTURE").unwrap());
        let scratch = root.join("ui/taller-3d");
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::copy(
            root.join("taller-3d/taller.sqlite3"),
            scratch.join("taller.sqlite3"),
        )
        .unwrap();
        let store = Store::open(&scratch.join("taller.sqlite3")).unwrap();
        let ui = Ui::new(&app, store);
        ui.window.present();
        assert_eq!(ui.price.text(), "AR$ 5.298,18");
        assert_eq!(ui.snapshot().value("customer"), "Inés Giménez");
        assert_eq!(ui.store.history().unwrap().len(), 1);
        assert_eq!(ui.snapshot().filaments[0].rate, "25000");
        for page in ["history", "products", "profiles", "template", "calculator"] {
            ui.show_page(page);
            assert_eq!(ui.stack.visible_child_name().as_deref(), Some(page));
        }
        ui.show_page("template");
        ui.refresh_preview();
        assert!(ui.template.get().unwrap().picture.paintable().is_some());
        ui.show_page("calculator");
        ui.printers.set_selected(1);
        assert_eq!(ui.snapshot().value("power"), "270");
        ui.entries["factor"].set_text("2,5");
        assert_eq!(ui.price.text(), "AR$ 3.311,36");
        ui.save_quote();
        assert_eq!(ui.store.history().unwrap().len(), 2);
        ui.save_quote();
        assert_eq!(ui.store.history().unwrap().len(), 2);
        let gcode = root.join("verified.gcode");
        let plates = orca::read(&gcode).unwrap();
        ui.apply_import(&gcode, "Archivo", &plates[0].1);
        assert_eq!(ui.snapshot().filaments.len(), 2);
        assert_eq!(ui.snapshot().value("minutes"), "23");
        ui.flush_draft();
        let saved: Draft = ui.store.get("settings", "draft").unwrap().unwrap();
        assert_eq!(saved.data.filaments.len(), 2);
        assert!(saved.data.imported.contains("verified.gcode"));
        ui.window.close();
    }
}
