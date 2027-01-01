"""Plantilla comercial en A4 compartida por la vista previa y la exportación."""
import base64
from datetime import date
from decimal import Decimal, ROUND_HALF_UP
import io
import re

import cairo

from core import money

PAGE = (595, 842)
PALETTES = {
    'Arena': ((0.36, 0.24, 0.23), (0.955, 0.929, 0.897)),
    'Verde': ((0.11, 0.32, 0.28), (0.898, 0.944, 0.918)),
    'Azul': ((0.13, 0.27, 0.44), (0.902, 0.935, 0.970)),
    'Grafito': ((0.18, 0.20, 0.23), (0.924, 0.930, 0.939)),
}
TEMPLATE_DEFAULTS = {
    'title': 'Presupuesto', 'business': '', 'tagline': '', 'delivery': '',
    'conditions': '', 'payment': '', 'contact': '', 'palette': 'Arena', 'logo': '',
}
MONTHS = 'enero febrero marzo abril mayo junio julio agosto septiembre octubre noviembre diciembre'.split()

def safe_filename(name):
    return re.sub(r'[^\w -]+', '', name).strip()[:60] or 'pieza'

def draw_quote(cr, values, result, day, reference, template):
    accent, tint = PALETTES.get(template.get('palette'), PALETTES['Arena'])
    ink = (0.105, 0.108, 0.108)
    muted = (0.31, 0.30, 0.29)
    line = (0.88, 0.86, 0.83)

    def rect(x, y, width, height, color):
        cr.set_source_rgb(*color)
        cr.rectangle(x, y, width, height)
        cr.fill()

    def font(size, bold=False, serif=False):
        cr.select_font_face('DejaVu Serif' if serif else 'DejaVu Sans',
                            cairo.FONT_SLANT_NORMAL,
                            cairo.FONT_WEIGHT_BOLD if bold else cairo.FONT_WEIGHT_NORMAL)
        cr.set_font_size(size)

    def measure(value):
        return cr.text_extents(value).x_advance

    def text(value, x, y, size=10, color=ink, bold=False, serif=False, width=None, right=False):
        value = ' '.join(str(value).split())
        font(size, bold, serif)
        if width and measure(value) > width:
            font(size * width / measure(value), bold, serif)
        cr.set_source_rgb(*color)
        cr.move_to(x - measure(value) if right else x, y)
        cr.show_text(value)

    def wrapped(value, x, y, width, rows, size=10, color=muted):
        value = value.strip()
        if not value:
            return
        paragraphs = [part for part in value.splitlines() if part.strip()]
        if len(paragraphs) > rows:
            paragraphs = paragraphs[:rows - 1] + [' · '.join(paragraphs[rows - 1:])]
        while True:
            font(size)
            lines = []
            for paragraph in paragraphs:
                current = ''
                for word in paragraph.split():
                    while measure(word) > width:
                        if current:
                            lines.append(current)
                            current = ''
                        n = len(word)
                        while measure(word[:n]) > width:
                            n -= 1
                        lines.append(word[:n])
                        word = word[n:]
                    candidate = f'{current} {word}'.strip()
                    if measure(candidate) > width:
                        lines.append(current)
                        candidate = word
                    current = candidate
                if current:
                    lines.append(current)
            if len(lines) <= rows:
                break
            size *= 0.91
        for index, entry in enumerate(lines):
            text(entry, x, y + index * 13, size, color)

    issued = date.fromisoformat(day)
    rect(0, 0, *PAGE, (0.998, 0.994, 0.985))
    rect(0, 0, 17, 842, tint)
    rect(17, 0, 2, 842, accent)
    text(template.get('title') or 'Presupuesto', 51, 95, 38, accent, serif=True, width=315)
    text(f'{reference}   /   {issued.day} de {MONTHS[issued.month - 1]} de {issued.year}',
         53, 124, 10, muted, width=307)

    business = template.get('business') or values.get('business', '')
    tagline = template.get('tagline', '')
    logo = template.get('logo', '')
    if business or tagline or logo:
        rect(384, 47, 162, 114, tint)
        if logo:
            image = cairo.ImageSurface.create_from_png(io.BytesIO(base64.b64decode(logo)))
            scale = min(132 / image.get_width(), 56 / image.get_height())
            cr.save()
            cr.translate(465 - image.get_width() * scale / 2, 57 + (56 - image.get_height() * scale) / 2)
            cr.scale(scale, scale)
            cr.set_source_surface(image)
            cr.paint()
            cr.restore()
        text(business, 398, 132 if logo else 97, 13, accent, bold=True, width=134)
        text(tagline, 398, 148 if logo else 117, 9, muted, width=134)

    text('Cliente', 53, 203, 18, accent, serif=True)
    text(values.get('customer') or 'Consumidor final', 53, 227, 12, ink, bold=True, width=310)
    text(values.get('customer_phone', ''), 53, 246, 10, muted, width=315)
    text(values.get('customer_address', ''), 53, 261, 10, muted, width=315)
    text('VIGENCIA', 398, 204, 9, accent, bold=True)
    text(f"{values.get('validity') or '0'} días desde la emisión", 398, 226, 10, muted, width=146)

    rect(53, 297, 493, 34, tint)
    text('Descripción', 66, 319, 11, accent, serif=True)
    text('Unid.', 335, 319, 10, accent, right=True)
    rounded_unit = money(result['unit'])
    unit = Decimal(result['unit']).quantize(Decimal('.01'), rounding=ROUND_HALF_UP)
    approximate = unit * int(result['quantity']) != Decimal(result['price'])
    text('Precio unit.*' if approximate else 'Precio unit.', 433, 319, 10, accent, right=True)
    text('Importe', 533, 319, 10, accent, right=True)
    wrapped(values['piece'], 66, 351, 216, 2, 11, ink)
    text(result['quantity'], 335, 351, width=57, right=True)
    text(rounded_unit, 433, 351, width=93, right=True)
    text(money(result['price']), 533, 351, width=94, right=True)
    rect(53, 375, 493, 1, line)
    if approximate:
        text('* Precio unitario redondeado', 66, 390, 8, muted)

    rect(274, 423, 272, 60, tint)
    text('TOTAL', 287, 449, 12, accent, bold=True)
    text('Pesos argentinos', 287, 466, 8, muted)
    text(money(result['price']), 533, 461, 20, ink, bold=True, width=170, right=True)

    y = 501
    for title, content, rows in (
        ('Plazo de entrega', values.get('delivery') or template.get('delivery', ''), 2),
        ('Forma de pago y condiciones', template.get('conditions', ''), 3),
        ('Observaciones', values.get('notes', ''), 4),
    ):
        if content and content.strip():
            text(title, 53, y, 10, accent, bold=True)
            wrapped(content, 53, y + 16, 487, rows)
            y += 20 + rows * 13

    rect(19, 704, 576, 138, tint)
    blocks = [(name, template.get(key, '')) for name, key in (
        ('Información para el pago', 'payment'), ('Datos de contacto', 'contact')
    ) if template.get(key, '').strip()]
    for index, (name, content) in enumerate(blocks):
        x = 53 + index * 249
        text(name, x, 733, 11, accent, bold=True)
        wrapped(content, x, 754, 232 if len(blocks) > 1 else 486, 4, 9)
    text(reference, 53, 824, 8, muted)
    text('1 / 1', 546, 824, 8, muted, right=True)

def quote_pdf(values, result, day, reference, template=None):
    buffer = io.BytesIO()
    with cairo.PDFSurface(buffer, *PAGE) as surface:
        surface.set_metadata(cairo.PDF_METADATA_TITLE, f'Presupuesto {reference}')
        canvas = cairo.Context(surface)
        draw_quote(canvas, values, result, day, reference, template or {})
        canvas.show_page()
    return buffer.getvalue()

def quote_preview(values, result, day, reference, template):
    surface = cairo.ImageSurface(cairo.FORMAT_ARGB32, PAGE[0] * 2, PAGE[1] * 2)
    canvas = cairo.Context(surface)
    canvas.scale(2, 2)
    draw_quote(canvas, values, result, day, reference, template)
    buffer = io.BytesIO()
    surface.write_to_png(buffer)
    return buffer.getvalue()
