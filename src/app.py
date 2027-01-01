#!/usr/bin/python3
"""LocalPrintCalc, aplicación GTK para presupuestar impresiones FDM."""
import base64
import copy
from datetime import date
from pathlib import Path
import sqlite3
from threading import Thread
import zipfile

import gi
gi.require_version('Gtk', '4.0')
gi.require_version('Adw', '1')
gi.require_version('GdkPixbuf', '2.0')
from gi.repository import Adw, Gdk, GdkPixbuf, Gio, GLib, Gtk, Pango

from core import FIELDS, PRINTER_FIELDS, Store, calculate, money, number, read_orca
from quote_pdf import PALETTES, TEMPLATE_DEFAULTS, quote_pdf, quote_preview, safe_filename

APP_ID = 'ar.taller3d.Presupuestos'
HERE = Path(__file__).resolve().parent

def box(vertical=True, spacing=10, css=None):
    widget = Gtk.Box(orientation=Gtk.Orientation.VERTICAL if vertical else Gtk.Orientation.HORIZONTAL,
                     spacing=spacing)
    if css:
        widget.add_css_class(css)
    return widget

def label(text, css=None):
    widget = Gtk.Label(label=text, xalign=0, wrap=True)
    if css:
        widget.add_css_class(css)
    return widget

def button(text, callback, css=None):
    widget = Gtk.Button(label=text)
    widget.connect('clicked', callback)
    if css:
        widget.add_css_class(css)
    return widget

def card(title=None):
    widget = box(spacing=12, css='card')
    widget.add_css_class('panel')
    if title:
        widget.append(label(title, 'section-title'))
    return widget

def scroller(widget):
    scroll = Gtk.ScrolledWindow(hscrollbar_policy=Gtk.PolicyType.NEVER, vexpand=True)
    scroll.set_child(widget)
    return scroll

def clear(widget):
    while child := widget.get_first_child():
        widget.remove(child)

def dropdown(names, title):
    widget = Gtk.DropDown.new_from_strings(names)
    widget.set_hexpand(True)
    widget.update_property([Gtk.AccessibleProperty.LABEL], [title])
    return widget

def selected(widget):
    item = widget.get_selected_item()
    return item.get_string() if item else ''

def read_logo(path):
    with path.open('rb') as stream:
        content = stream.read(12 * 1024 * 1024 + 1)
    if len(content) > 12 * 1024 * 1024:
        raise ValueError('El logo debe pesar hasta 12 MiB.')
    if content.startswith(b'\x89PNG\r\n\x1a\n'):
        kind = 'png'
    elif content.startswith(b'\xff\xd8\xff'):
        kind = 'jpeg'
    else:
        raise ValueError('Elegí un archivo PNG o JPG válido.')
    loader = GdkPixbuf.PixbufLoader.new_with_type(kind)
    def size_prepared(reader, width, height):
        scale = min(1, 800 / max(width, height))
        reader.set_size(max(1, round(width * scale)), max(1, round(height * scale)))
    loader.connect('size-prepared', size_prepared)
    try:
        loader.write(content)
    finally:
        loader.close()
    image = loader.get_pixbuf()
    if image is None:
        raise ValueError('El archivo no contiene una imagen válida.')
    success, png = image.save_to_bufferv('png', [], [])
    if not success:
        raise ValueError('No se pudo copiar el logo.')
    return base64.b64encode(png).decode('ascii')

class Window(Adw.ApplicationWindow):
    def __init__(self, app):
        super().__init__(application=app, title='LocalPrintCalc', default_width=1210, default_height=855)
        self.set_size_request(825, 570)
        self.store = Store(Path(GLib.get_user_data_dir()) / 'taller-3d' / 'taller.sqlite3')
        self.entries = {}
        self.filaments = []
        self.saved = None
        self.imported = ''
        self.draft_timer = 0
        self.loading = True
        self.busy_import = False
        self.pdf_settings = TEMPLATE_DEFAULTS | self.store.list('settings').get('pdf', {})
        self.preview_timer = 0

        shell = Adw.ToolbarView()
        shell.add_css_class('taller-shell')
        header = Adw.HeaderBar()
        header.set_title_widget(Adw.WindowTitle(title='LocalPrintCalc', subtitle='Presupuestos de impresión FDM'))
        style = self.store.list('settings').get('theme', 'Sistema')
        themes = dropdown(['Sistema', 'Claro', 'Oscuro'], 'Tema de la aplicación')
        themes.set_hexpand(False)
        themes.set_selected(['Sistema', 'Claro', 'Oscuro'].index(style))
        themes.connect('notify::selected', lambda *_: self.set_theme(selected(themes)))
        header.pack_end(themes)
        self.set_theme(style)
        shell.add_top_bar(header)
        self.set_content(shell)

        work = box(False, spacing=0)
        self.overlay = Adw.ToastOverlay()
        self.overlay.set_child(work)
        shell.set_content(self.overlay)
        sidebar = box(css='sidebar')
        sidebar.append(label('LocalPrintCalc', 'brand'))
        sidebar.append(Gtk.Separator())
        work.append(sidebar)
        work.append(Gtk.Separator(orientation=Gtk.Orientation.VERTICAL))

        self.stack = Gtk.Stack(hexpand=True, hhomogeneous=False, vhomogeneous=False)
        self.navigation = {}
        work.append(self.stack)
        for key, title, icon in (
            ('calculator', 'Calculadora', 'accessories-calculator-symbolic'),
            ('history', 'Presupuestos', 'document-open-recent-symbolic'),
            ('products', 'Productos', 'package-x-generic-symbolic'),
            ('profiles', 'Perfiles', 'preferences-system-symbolic'),
            ('template', 'Personalizar PDF', 'applications-graphics-symbolic'),
        ):
            item = Gtk.Button()
            row = box(False, 8)
            row.append(Gtk.Image.new_from_icon_name(icon))
            row.append(label(title))
            item.set_child(row)
            item.add_css_class('flat')
            item.connect('clicked', lambda _, page=key: self.show_page(page))
            sidebar.append(item)
            self.navigation[key] = item
        self.stack.add_named(self.calculator_page(), 'calculator')
        for page in ('history', 'products', 'profiles'):
            self.stack.add_named(scroller(box(css='workspace')), page)
        self.stack.add_named(self.template_page(), 'template')
        self.show_page('calculator')
        self.refresh_printers()
        draft = self.store.list('settings').get('draft')
        if draft:
            self.load(draft['data'], draft.get('saved'))
        self.loading = False
        self.update()
        self.connect('close-request', self.close_draft)

    def set_theme(self, title):
        schemes = {'Sistema': Adw.ColorScheme.DEFAULT, 'Claro': Adw.ColorScheme.FORCE_LIGHT,
                   'Oscuro': Adw.ColorScheme.FORCE_DARK}
        Adw.StyleManager.get_default().set_color_scheme(schemes[title])
        self.store.save('settings', 'theme', title)

    def field(self, key):
        title, initial = FIELDS[key]
        entry = Gtk.Entry(text=initial, hexpand=True, width_chars=8, max_width_chars=15,
                          max_length=240 if key == 'notes' else 80)
        if key not in ('business', 'customer', 'piece', 'notes', 'customer_phone', 'customer_address', 'delivery'):
            entry.set_input_purpose(Gtk.InputPurpose.NUMBER)
        widget = self.labeled(title, entry)
        self.entries[key] = entry
        entry.connect('changed', self.changed)
        return widget

    def labeled(self, title, entry):
        widget = box(spacing=4)
        caption = label(title, 'field-label')
        caption.set_mnemonic_widget(entry)
        entry.update_property([Gtk.AccessibleProperty.LABEL], [title])
        widget.append(caption)
        widget.append(entry)
        return widget

    def fields(self, keys, columns=2):
        grid = Gtk.Grid(column_spacing=10, row_spacing=10, column_homogeneous=True)
        for i, key in enumerate(keys):
            grid.attach(self.field(key), i % columns, i // columns, 1, 1)
        return grid

    def calculator_page(self):
        root = box(spacing=17, css='workspace')
        top = box(False, 12)
        heading = label('Calculadora de precios', 'hero-title')
        heading.set_hexpand(True)
        top.append(heading)
        top.append(button('Nueva', lambda _: self.new_quote(), 'flat'))
        top.append(button('Importar OrcaSlicer', self.pick_import, 'suggested-action'))
        root.append(top)
        self.import_status = label('', 'dim-label')
        self.import_status.set_visible(False)
        root.append(self.import_status)

        columns = box(False, 14)
        columns.set_vexpand(True)
        root.append(columns)
        left = box(spacing=14, css='form-column')
        left_scroll = scroller(left)
        left_scroll.set_hexpand(True)
        columns.append(left_scroll)
        right = box(spacing=14, css='summary-column')
        right_scroll = scroller(right)
        right_scroll.set_size_request(323, -1)
        columns.append(right_scroll)

        job = card('Pieza y lote')
        job.append(self.fields(('piece', 'quantity')))
        job.append(self.fields(('hours', 'minutes', 'seconds'), 3))
        job.append(label('Ingresá el tiempo y el filamento totales del lote.', 'dim-label'))
        left.append(job)

        material = card('Filamentos')
        self.filament_box = box(spacing=11)
        material.append(self.filament_box)
        material.append(button('Añadir filamento', lambda _: self.add_filament(), 'flat'))
        self.add_filament()
        left.append(material)

        machine = card('Impresora y electricidad')
        self.printers = dropdown(['Elegir perfil'], 'Perfil de impresora')
        self.printers.connect('notify::selected', self.apply_printer)
        profile = box(False)
        profile.append(self.printers)
        profile.append(button('Guardar perfil', self.save_printer))
        machine.append(profile)
        machine.append(self.fields(('power', 'electricity', 'life', 'parts', 'machine', 'risk')))
        left.append(machine)

        extras = card('Servicios e insumos')
        extras.append(self.fields(('labor', 'design', 'finish', 'pack', 'extras', 'extras_markup', 'shipping')))
        left.append(extras)

        client = card('Datos del presupuesto')
        client.append(self.fields(('business', 'customer', 'customer_phone', 'customer_address', 'validity', 'delivery')))
        client.append(self.field('notes'))
        left.append(client)

        margin = card('Multiplicador de venta')
        factors = Gtk.FlowBox(selection_mode=Gtk.SelectionMode.NONE, max_children_per_line=3,
                              min_children_per_line=3, column_spacing=4, row_spacing=4)
        self.factor_buttons = {}
        for option in ('2', '2.5', '3', '3.5', '4', '5'):
            control = button('×' + option.replace('.', ','), lambda _, value=option:
                             self.entries['factor'].set_text(value))
            self.factor_buttons[option] = control
            factors.append(control)
        margin.append(factors)
        margin.append(self.field('factor'))
        explanation = Gtk.Expander(label='Cómo se calcula')
        details = label('El recargo por fallos se aplica al filamento, la luz y la máquina. '
                        'El multiplicador se aplica a ese subtotal y a los servicios y el embalaje. '
                        'Los insumos tienen su propio recargo y el envío se suma al costo indicado.', 'dim-label')
        details.set_max_width_chars(31)
        explanation.set_child(details)
        margin.append(explanation)
        right.append(margin)

        summary = card('Resumen del lote')
        self.summary_lines = box(spacing=1)
        summary.append(self.summary_lines)
        total = box(spacing=4, css='summary-total')
        total.append(label('Total a cobrar', 'heading'))
        self.price = label('AR$ 0,00', 'total-number')
        self.price.set_wrap(False)
        self.price.set_ellipsize(Pango.EllipsizeMode.END)
        total.append(self.price)
        self.unit = label('')
        total.append(self.unit)
        summary.append(total)
        self.error = label('', 'error')
        self.error.set_max_width_chars(32)
        summary.append(self.error)
        self.save_button = button('Guardar presupuesto', self.save_quote)
        self.pdf_button = button('Exportar PDF', self.export_current, 'suggested-action')
        self.product_button = button('Guardar como producto', self.save_product, 'flat')
        for control in (self.save_button, self.pdf_button, self.product_button):
            summary.append(control)
        right.append(summary)
        return root

    def add_filament(self, data=None):
        data = data or {'name': '', 'grams': '', 'rate': ''}
        parent = box(spacing=5)
        tools = box(False, 6)
        profiles = self.store.list('material')
        combo = dropdown(['Elegir material'] + list(profiles), 'Perfil de filamento')
        tools.append(combo)
        parent.append(tools)
        grid = Gtk.Grid(column_spacing=8, column_homogeneous=True)
        record = {}
        for index, (key, title) in enumerate((('name', 'Material o color'), ('grams', 'Gramos'), ('rate', 'AR$/kg'))):
            entry = Gtk.Entry(text=data[key], hexpand=True, width_chars=6, max_width_chars=12, max_length=80)
            if key != 'name':
                entry.set_input_purpose(Gtk.InputPurpose.NUMBER)
            entry.connect('changed', self.changed)
            record[key] = entry
            grid.attach(self.labeled(title, entry), index, 0, 1, 1)
        def apply_material(*_):
            profile = self.store.list('material').get(selected(combo))
            if combo.get_selected() > 0 and profile:
                record['name'].set_text(selected(combo))
                record['rate'].set_text(profile['rate'])
        combo.connect('notify::selected', apply_material)
        record['combo'] = combo
        tools.append(button('Guardar material', lambda _: self.save_material(record)))
        icon = Gtk.Button(icon_name='list-remove-symbolic', tooltip_text='Quitar filamento')
        icon.connect('clicked', lambda _: self.remove_filament(record, parent))
        tools.append(icon)
        parent.append(grid)
        self.filaments.append(record)
        self.filament_box.append(parent)
        self.changed()

    def remove_filament(self, record, widget):
        if len(self.filaments) == 1:
            for key in ('name', 'grams', 'rate'):
                record[key].set_text('')
            record['combo'].set_selected(0)
        else:
            self.filaments.remove(record)
            self.filament_box.remove(widget)
        self.changed()

    def reset_filaments(self, rows):
        clear(self.filament_box)
        self.filaments.clear()
        for row in rows or [None]:
            self.add_filament(row)

    def snapshot(self):
        return dict(values={key: entry.get_text().strip() for key, entry in self.entries.items()},
                    filaments=[{key: row[key].get_text().strip() for key in ('name', 'grams', 'rate')}
                               for row in self.filaments], imported=self.imported)

    def load(self, data, saved=None):
        self.loading = True
        for key, entry in self.entries.items():
            entry.set_text(data.get('values', {}).get(key, FIELDS[key][1]))
        self.reset_filaments(data.get('filaments', []))
        self.printers.set_selected(0)
        self.set_import_status(data.get('imported', ''))
        self.saved = saved
        self.loading = False
        self.update()
        self.schedule_draft()

    def new_quote(self):
        self.load({'values': {'business': self.entries['business'].get_text()}})
        self.show_page('calculator')
        self.toast('Nueva cotización')

    def changed(self, *_):
        if self.loading:
            return
        self.saved = None
        self.update()
        self.schedule_draft()

    def schedule_draft(self):
        if self.draft_timer:
            GLib.source_remove(self.draft_timer)
        self.draft_timer = GLib.timeout_add(350, self.close_draft)

    def close_draft(self, *_):
        if self.draft_timer:
            GLib.source_remove(self.draft_timer)
            self.draft_timer = 0
        try:
            self.store.save('settings', 'draft', dict(data=self.snapshot(), saved=self.saved))
        except sqlite3.Error as error:
            self.toast(f'No se pudo guardar el borrador. {error}')
        return False

    def result_line(self, title, value, strong=False):
        line = box(False, 10, 'line-item')
        name = label(title, 'heading' if strong else None)
        name.set_hexpand(True)
        line.append(name)
        line.append(label(money(value), 'heading' if strong else None))
        self.summary_lines.append(line)

    def update(self):
        data = self.snapshot()
        clear(self.summary_lines)
        try:
            factor = number(data['values']['factor'])
        except ValueError:
            factor = None
        for option, control in self.factor_buttons.items():
            if factor == number(option):
                control.add_css_class('suggested-action')
            else:
                control.remove_css_class('suggested-action')
        try:
            result = calculate(data['values'], data['filaments'])
        except ValueError as error:
            self.price.set_text('—')
            self.unit.set_text('')
            self.error.set_text(str(error))
            self.error.set_visible(True)
            valid = False
        else:
            for title, value in result['lines']:
                if value or title in ('Filamento', 'Electricidad', 'Desgaste y repuestos', 'Recargo por fallos'):
                    self.result_line(title, value)
            self.result_line('Costo estimado', result['cost'], True)
            self.result_line('Ganancia estimada', result['profit'])
            self.price.set_text(money(result['price']))
            self.unit.set_text(f"{money(result['unit'])} por unidad · aprox.")
            self.error.set_visible(False)
            valid = True
        for control in (self.save_button, self.pdf_button, self.product_button):
            control.set_sensitive(valid)

    def toast(self, text):
        self.overlay.add_toast(Adw.Toast(title=text, timeout=4))

    def alert(self, title, message):
        dialog = Adw.AlertDialog(heading=title, body=message)
        dialog.add_response('close', 'Cerrar')
        dialog.present(self)

    def confirm(self, title, message, action, callback, destructive=False):
        dialog = Adw.AlertDialog(heading=title, body=message)
        dialog.add_response('cancel', 'Cancelar')
        dialog.add_response('yes', action)
        if destructive:
            dialog.set_response_appearance('yes', Adw.ResponseAppearance.DESTRUCTIVE)
        dialog.set_default_response('cancel')
        dialog.connect('response', lambda _, response: callback() if response == 'yes' else None)
        dialog.present(self)

    def named_record(self, kind, title, initial, data, refresh):
        dialog = Adw.AlertDialog(heading=title)
        entry = Gtk.Entry(text=initial, placeholder_text='Nombre', max_length=80)
        dialog.set_extra_child(entry)
        dialog.add_response('cancel', 'Cancelar')
        dialog.add_response('save', 'Guardar')
        dialog.set_default_response('save')
        dialog.set_response_enabled('save', bool(initial.strip()))
        entry.connect('changed', lambda _: dialog.set_response_enabled('save', bool(entry.get_text().strip())))

        def response(_, answer):
            if answer != 'save':
                return
            name = entry.get_text().strip()
            def save():
                try:
                    self.store.save(kind, name, data)
                    refresh()
                    self.toast(f'{name} guardado')
                except sqlite3.Error as error:
                    self.alert('No se pudo guardar', str(error))
            if name in self.store.list(kind):
                self.confirm('Actualizar registro', f'Ya existe «{name}».', 'Actualizar', save)
            else:
                save()
        dialog.connect('response', response)
        dialog.present(self)

    def refresh_printers(self):
        self.printers.set_model(Gtk.StringList.new(['Elegir perfil'] + list(self.store.list('printer'))))
        self.printers.set_selected(0)

    def refresh_materials(self):
        names = list(self.store.list('material'))
        for filament in self.filaments:
            combo = filament['combo']
            combo.set_model(Gtk.StringList.new(['Elegir material'] + names))
            combo.set_selected(0)

    def apply_printer(self, *_):
        if self.loading or self.printers.get_selected() == 0:
            return
        data = self.store.list('printer').get(selected(self.printers))
        if data:
            for key in PRINTER_FIELDS:
                self.entries[key].set_text(data[key])

    def save_printer(self, _):
        data = {key: self.entries[key].get_text().strip() for key in PRINTER_FIELDS}
        try:
            if (number(data['parts']) or number(data['machine'])) and not number(data['life']):
                raise ValueError('Ingresá la vida útil de la impresora en horas.')
            for value in data.values():
                number(value)
        except ValueError as error:
            self.alert('Revisá el perfil', str(error))
            return
        initial = selected(self.printers) if self.printers.get_selected() else ''
        self.named_record('printer', 'Guardar impresora', initial, data, self.refresh_printers)

    def save_material(self, row):
        rate = row['rate'].get_text().strip()
        try:
            number(rate)
            if not rate:
                raise ValueError('Ingresá el precio por kilogramo.')
        except ValueError as error:
            self.alert('Revisá el material', str(error))
            return
        self.named_record('material', 'Guardar material', row['name'].get_text(),
                          {'rate': rate}, self.refresh_materials)

    def validated_snapshot(self):
        data = self.snapshot()
        values = data['values']
        if not values['piece']:
            raise ValueError('Ingresá el nombre de la pieza.')
        if not any(number(values[key]) for key in ('hours', 'minutes', 'seconds')):
            raise ValueError('Ingresá el tiempo total de impresión.')
        if not any(number(row['grams']) for row in data['filaments']):
            raise ValueError('Ingresá el peso total de impresión.')
        if any(number(row['grams']) and not row['rate'] for row in data['filaments']):
            raise ValueError('Ingresá el precio por kg de cada filamento usado. Para material sin costo, ingresá 0.')
        days = number(values['validity'])
        if days != int(days) or days > 3650:
            raise ValueError('Ingresá una validez de 0 a 3650 días.')
        values['validity'] = str(int(days))
        return data, calculate(values, data['filaments'])

    def save_quote(self, *_):
        try:
            data, result = self.validated_snapshot()
            key, day = self.ensure_saved(data, result)
        except (ValueError, sqlite3.Error) as error:
            self.alert('No se pudo guardar', str(error))
            return
        self.toast(f'Presupuesto P-{key:04d} guardado')

    def ensure_saved(self, data, result):
        if self.saved is None:
            day = date.today().isoformat()
            data['commercial'] = {key: str(result[key]) for key in ('price', 'unit', 'quantity')}
            self.saved = self.store.quote(data), day
            self.schedule_draft()
        return self.saved

    def save_product(self, _):
        try:
            data, _result = self.validated_snapshot()
        except ValueError as error:
            self.alert('Revisá la pieza', str(error))
            return
        for key in ('customer', 'customer_phone', 'customer_address', 'delivery', 'notes'):
            data['values'][key] = ''
        self.named_record('product', 'Guardar producto', data['values']['piece'], data, lambda: None)

    def export_current(self, _):
        try:
            data, result = self.validated_snapshot()
        except ValueError as error:
            self.alert('Revisá el presupuesto', str(error))
            return
        self.export_dialog(data, result, self.saved)

    def export_dialog(self, data, result, saved=None):
        source = self.snapshot()
        dialog = Gtk.FileDialog(title='Exportar presupuesto en PDF', modal=True)
        dialog.set_initial_name(f"Presupuesto - {safe_filename(data['values']['piece'])}.pdf")
        def completed(request, response):
            try:
                file = request.save_finish(response)
                if file.get_basename() and not file.get_basename().lower().endswith('.pdf'):
                    raise ValueError('Usá la extensión .pdf en el nombre del archivo.')
                if saved:
                    key, day = saved
                elif self.snapshot() == source:
                    key, day = self.ensure_saved(data, result)
                else:
                    day = date.today().isoformat()
                    data['commercial'] = {k: str(result[k]) for k in ('price', 'unit', 'quantity')}
                    key = self.store.quote(data)
                content = quote_pdf(data['values'], result, day, f'P-{key:04d}', self.pdf_settings)
                file.replace_contents(content, None, False, Gio.FileCreateFlags.NONE, None)
            except GLib.Error as error:
                if not error.matches(Gtk.dialog_error_quark(), Gtk.DialogError.DISMISSED):
                    self.alert('No se pudo exportar', error.message)
                return
            except (ValueError, OSError, sqlite3.Error) as error:
                self.alert('No se pudo exportar', str(error))
                return
            self.toast('Presupuesto exportado en PDF')
        dialog.save(self, None, completed)

    def set_import_status(self, message):
        self.imported = message
        self.import_status.set_text(message)
        self.import_status.set_visible(bool(message))

    def pick_import(self, _):
        if self.busy_import:
            return
        dialog = Gtk.FileDialog(title='Abrir archivo laminado de OrcaSlicer')
        filters = Gio.ListStore.new(Gtk.FileFilter)
        file_filter = Gtk.FileFilter()
        file_filter.set_name('Archivos laminados (.gcode, .gcode.3mf)')
        for pattern in ('*.gcode', '*.3mf', '*.GCODE', '*.3MF'):
            file_filter.add_pattern(pattern)
        filters.append(file_filter)
        dialog.set_filters(filters)
        def completed(request, response):
            try:
                path = request.open_finish(response).get_path()
            except GLib.Error as error:
                if not error.matches(Gtk.dialog_error_quark(), Gtk.DialogError.DISMISSED):
                    self.alert('No se pudo abrir', error.message)
                return
            if not path:
                self.alert('Elegí un archivo local', 'Guardá el archivo en tu computadora y volvé a abrirlo.')
                return
            self.busy_import = True
            self.toast('Leyendo las estimaciones de OrcaSlicer')
            Thread(target=self.read_import, args=(Path(path),), daemon=True).start()
        dialog.open(self, None, completed)

    def read_import(self, path):
        try:
            results = read_orca(path)
        except (ValueError, OSError, RuntimeError, zipfile.BadZipFile) as error:
            GLib.idle_add(self.finish_import, path, None, str(error))
        else:
            GLib.idle_add(self.finish_import, path, results, None)

    def finish_import(self, path, results, error):
        self.busy_import = False
        if error:
            self.alert('No se pudo importar', error)
        elif len(results) == 1:
            plate, stats = next(iter(results.items()))
            self.confirm_import(path, plate, stats)
        else:
            dialog = Adw.AlertDialog(heading='Elegí una placa', body=path.name)
            plates = dropdown(list(results), 'Placa laminada')
            dialog.set_extra_child(plates)
            dialog.add_response('cancel', 'Cancelar')
            dialog.add_response('import', 'Continuar')
            dialog.set_default_response('import')
            dialog.connect('response', lambda _, answer: self.confirm_import(
                path, selected(plates), results[selected(plates)]) if answer == 'import' else None)
            dialog.present(self)
        return False

    def confirm_import(self, path, plate, stats):
        values = self.snapshot()
        replace = any(values['values'][key] not in ('', '0') for key in ('hours', 'minutes', 'seconds'))
        replace = replace or any(row['grams'] for row in values['filaments'])
        if replace:
            self.confirm('Reemplazar datos de impresión',
                         'Se cargarán el tiempo y los pesos del archivo. Revisá los precios de los filamentos antes de cotizar.',
                         'Importar', lambda: self.apply_import(path, plate, stats))
        else:
            self.apply_import(path, plate, stats)

    def apply_import(self, path, plate, stats):
        time, weights = stats
        hours, remainder = divmod(time, 3600)
        minutes, seconds = divmod(remainder, 60)
        filename = path.name
        piece = filename[:-10] if filename.lower().endswith('.gcode.3mf') else path.stem
        old = self.snapshot()
        data = copy.deepcopy(old)
        data['values'].update(hours=str(hours), minutes=str(minutes), seconds=str(seconds))
        if not data['values']['piece']:
            data['values']['piece'] = piece
        previous = old['filaments'][0] if len(old['filaments']) == len(weights) == 1 else {}
        data['filaments'] = [
            dict(name=previous.get('name') or f'Filamento {index}', grams=format(weight, 'f'),
                 rate=previous.get('rate', '')) for index, weight in weights
        ]
        suffix = f' · {plate}' if plate != 'Archivo' else ''
        data['imported'] = f'OrcaSlicer · {filename}{suffix}'
        self.load(data)
        self.show_page('calculator')
        self.toast('Importado. Revisá el precio por kg y las unidades del lote.')

    def template_page(self):
        root = box(spacing=15, css='workspace')
        heading = box(False, 12)
        title = label('Personalizar PDF', 'hero-title')
        title.set_hexpand(True)
        heading.append(title)
        self.template_save = button('Guardar plantilla', self.save_template, 'suggested-action')
        self.template_save.set_sensitive(False)
        heading.append(self.template_save)
        root.append(heading)

        columns = box(False, 16)
        columns.set_vexpand(True)
        root.append(columns)
        controls = box(spacing=14, css='form-column')
        left = scroller(controls)
        left.set_size_request(310, -1)
        columns.append(left)

        self.template_widgets = {}
        self.template_logo = self.pdf_settings['logo']
        identity = card('Identidad del taller')
        identity.append(self.template_field('title', 'Título del documento', 44))
        identity.append(self.template_field('business', 'Nombre comercial', 60))
        identity.append(self.template_field('tagline', 'Subtítulo', 70))
        self.template_palette = dropdown(list(PALETTES), 'Color del documento')
        self.template_palette.set_selected(list(PALETTES).index(self.pdf_settings['palette']))
        self.template_palette.connect('notify::selected', self.template_changed)
        identity.append(self.labeled('Color del documento', self.template_palette))
        logo_controls = box(False, 6)
        logo_controls.append(button('Cargar logo', self.pick_logo))
        self.remove_logo = button('Quitar', lambda _: self.set_logo(''), 'flat')
        self.remove_logo.set_sensitive(bool(self.template_logo))
        logo_controls.append(self.remove_logo)
        identity.append(logo_controls)
        self.logo_status = label('Logo cargado' if self.template_logo else 'PNG o JPG', 'dim-label')
        identity.append(self.logo_status)
        controls.append(identity)

        conditions = card('Condiciones del presupuesto')
        conditions.append(self.template_field('delivery', 'Plazo de entrega habitual', 105))
        conditions.append(self.template_field('conditions', 'Forma de pago y condiciones', 220, multiline=True))
        controls.append(conditions)
        footer = card('Pie del documento')
        footer.append(self.template_field('payment', 'Información para el pago', 220, multiline=True))
        footer.append(self.template_field('contact', 'Datos de contacto', 220, multiline=True))
        controls.append(footer)

        preview = card('Vista previa A4')
        preview.set_hexpand(True)
        self.preview_caption = label('', 'dim-label')
        preview.append(self.preview_caption)
        self.template_picture = Gtk.Picture(can_shrink=True, content_fit=Gtk.ContentFit.CONTAIN,
                                            hexpand=True, vexpand=True)
        self.template_picture.set_alternative_text('Vista previa del presupuesto')
        self.template_picture.add_css_class('pdf-preview')
        preview.append(self.template_picture)
        columns.append(preview)
        return root

    def template_field(self, key, title, limit, multiline=False):
        if multiline:
            widget = Gtk.TextView(wrap_mode=Gtk.WrapMode.WORD_CHAR, top_margin=7, bottom_margin=7,
                                  left_margin=8, right_margin=8)
            widget.get_buffer().set_text(self.pdf_settings[key])
            def changed(buffer):
                if buffer.get_char_count() > limit:
                    buffer.delete(buffer.get_iter_at_offset(limit), buffer.get_end_iter())
                self.template_changed()
            widget.get_buffer().connect('changed', changed)
            field = Gtk.ScrolledWindow(hscrollbar_policy=Gtk.PolicyType.NEVER, min_content_height=74)
            field.set_child(widget)
            field.set_has_frame(True)
            control = self.labeled(title, field)
            widget.update_property([Gtk.AccessibleProperty.LABEL], [title])
        else:
            widget = Gtk.Entry(text=self.pdf_settings[key], max_length=limit, width_chars=15)
            widget.connect('changed', self.template_changed)
            control = self.labeled(title, widget)
        self.template_widgets[key] = widget
        return control

    def template_values(self):
        data = {}
        for key, field in self.template_widgets.items():
            if isinstance(field, Gtk.TextView):
                buffer = field.get_buffer()
                data[key] = buffer.get_text(buffer.get_start_iter(), buffer.get_end_iter(), False).strip()
            else:
                data[key] = field.get_text().strip()
        data.update(palette=selected(self.template_palette), logo=self.template_logo)
        return data

    def template_changed(self, *_):
        self.template_save.set_sensitive(self.pdf_settings != self.template_values())
        self.schedule_preview()

    def schedule_preview(self):
        if self.preview_timer:
            GLib.source_remove(self.preview_timer)
        self.preview_timer = GLib.timeout_add(160, self.update_preview)

    def update_preview(self):
        self.preview_timer = 0
        data = self.snapshot()
        values = data['values']
        try:
            result = calculate(values, data['filaments'])
        except ValueError:
            result = None
        if not values['piece'] or not result or not result['price']:
            values = dict(values, piece='Soporte de escritorio en PLA', customer='Cliente de ejemplo',
                          customer_phone='', customer_address='', delivery='', notes='')
            result = dict(quantity=2, unit='8500', price='17000')
            caption = 'Datos de ejemplo. El PDF final usa los datos de cada presupuesto.'
        else:
            caption = 'Vista previa con los datos de tu presupuesto actual.'
        key, day = self.saved or (0, date.today().isoformat())
        reference = f'P-{key:04d}' if key else 'VISTA PREVIA'
        rendered = quote_preview(values, result, day, reference, self.template_values())
        texture = Gdk.Texture.new_from_bytes(GLib.Bytes.new(rendered))
        self.template_picture.set_paintable(texture)
        self.preview_caption.set_text(caption)
        return False

    def save_template(self, *_):
        data = self.template_values()
        try:
            self.store.save('settings', 'pdf', data)
        except sqlite3.Error as error:
            self.alert('No se pudo guardar la plantilla', str(error))
            return
        self.pdf_settings = data
        self.template_save.set_sensitive(False)
        self.toast('Plantilla PDF guardada. Se aplicará a las próximas exportaciones.')

    def set_logo(self, encoded):
        self.template_logo = encoded
        self.remove_logo.set_sensitive(bool(encoded))
        self.logo_status.set_text('Logo cargado' if encoded else 'PNG o JPG')
        self.template_changed()

    def pick_logo(self, _):
        dialog = Gtk.FileDialog(title='Elegir logo PNG o JPG', modal=True)
        filters = Gio.ListStore.new(Gtk.FileFilter)
        images = Gtk.FileFilter(name='Imágenes PNG y JPEG')
        images.add_mime_type('image/png')
        images.add_mime_type('image/jpeg')
        filters.append(images)
        dialog.set_filters(filters)

        def finished(request, response):
            try:
                path = request.open_finish(response).get_path()
                if not path:
                    raise ValueError('Elegí una imagen guardada en la computadora.')
                self.set_logo(read_logo(Path(path)))
            except GLib.Error as error:
                if not error.matches(Gtk.dialog_error_quark(), Gtk.DialogError.DISMISSED):
                    self.alert('No se pudo cargar el logo', error.message)
            except (OSError, ValueError) as error:
                self.alert('No se pudo cargar el logo', str(error))
        dialog.open(self, None, finished)

    def show_page(self, name):
        if name in ('history', 'products', 'profiles'):
            self.refresh_archive(name)
        elif name == 'template':
            self.schedule_preview()
        self.stack.set_visible_child_name(name)
        for key, control in self.navigation.items():
            if name == key:
                control.remove_css_class('flat')
                control.add_css_class('nav-selected')
            else:
                control.remove_css_class('nav-selected')
                control.add_css_class('flat')

    def refresh_archive(self, page):
        root = self.stack.get_child_by_name(page).get_child()
        # Gtk.ScrolledWindow wraps non-scrollable content in a viewport.
        if isinstance(root, Gtk.Viewport):
            root = root.get_child()
        clear(root)
        if page == 'history':
            root.append(label('Presupuestos guardados', 'hero-title'))
            history = self.store.history()
            if not history:
                root.append(label('Los presupuestos que guardes o exportes aparecerán acá.', 'dim-label'))
            for key, day, data in history:
                commercial = data.get('commercial') or calculate(data['values'], data['filaments'])
                saved = (key, day)
                subtitle = f"P-{key:04d} · {day} · {money(commercial['price'])}"
                actions = [
                    ('Abrir', lambda _, d=data, s=saved: self.open_record(d, s)),
                    ('PDF', lambda _, d=data, r=commercial, s=saved: self.export_dialog(d, r, s)),
                    ('Eliminar', lambda _, k=key: self.remove_record('quote', k, page)),
                ]
                root.append(self.archive_row(data['values']['piece'], subtitle, actions))
        elif page == 'products':
            root.append(label('Productos guardados', 'hero-title'))
            products = self.store.list('product')
            if not products:
                root.append(label('Guardá una pieza como producto para volver a cotizarla.', 'dim-label'))
            for name, data in products.items():
                result = calculate(data['values'], data['filaments'])
                subtitle = f"{result['quantity']} unidades · {money(result['price'])} por lote"
                root.append(self.archive_row(name, subtitle, [
                    ('Cotizar', lambda _, d=data: self.open_record(d)),
                    ('Eliminar', lambda _, n=name: self.remove_record('product', n, page)),
                ]))
        else:
            root.append(label('Perfiles', 'hero-title'))
            for kind, heading in (('printer', 'Impresoras'), ('material', 'Materiales')):
                root.append(label(heading, 'section-title'))
                records = self.store.list(kind)
                if not records:
                    root.append(label('Podés crear un perfil desde la calculadora.', 'dim-label'))
                for name, data in records.items():
                    subtitle = f"{data['power'] or '0'} W · {data['life'] or '0'} h de vida útil" if kind == 'printer' else f"{money(number(data['rate']))} / kg"
                    root.append(self.archive_row(name, subtitle, [
                        ('Eliminar', lambda _, k=kind, n=name: self.remove_record(k, n, page)),
                    ]))

    def archive_row(self, title, subtitle, actions):
        row = box(False, 8, 'card')
        row.add_css_class('archive-item')
        description = box(spacing=4)
        description.set_hexpand(True)
        description.append(label(title, 'heading'))
        description.append(label(subtitle, 'dim-label'))
        row.append(description)
        for name, action in actions:
            control = button(name, action, 'flat')
            control.set_valign(Gtk.Align.CENTER)
            row.append(control)
        return row

    def open_record(self, data, saved=None):
        self.load(data, saved)
        self.show_page('calculator')

    def remove_record(self, kind, key, page):
        def remove():
            try:
                if kind == 'quote':
                    self.store.remove_quote(key)
                    if self.saved and self.saved[0] == key:
                        self.saved = None
                        self.schedule_draft()
                else:
                    self.store.remove(kind, key)
                self.refresh_printers()
                self.refresh_materials()
                self.refresh_archive(page)
            except sqlite3.Error as error:
                self.alert('No se pudo eliminar', str(error))
        self.confirm('Eliminar registro', 'El registro se borrará de esta computadora.',
                     'Eliminar', remove, destructive=True)

class Application(Adw.Application):
    def __init__(self):
        super().__init__(application_id=APP_ID)
        GLib.set_application_name('LocalPrintCalc')

    def do_activate(self):
        window = self.get_active_window()
        if window is None:
            provider = Gtk.CssProvider()
            provider.load_from_path(str(HERE / 'style.css'))
            Gtk.StyleContext.add_provider_for_display(Gdk.Display.get_default(), provider,
                                                      Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
            window = Window(self)
        window.present()

if __name__ == '__main__':
    raise SystemExit(Application().run())
