"""Cálculos, datos locales e importación de OrcaSlicer."""
from datetime import date
from decimal import Decimal, InvalidOperation, ROUND_HALF_UP
import json
from pathlib import Path
import re
import sqlite3
import zipfile

D = Decimal
ZERO = D(0)

def number(value):
    value = str(value).strip()
    if ',' in value:
        value = value.replace('.', '').replace(',', '.')
    try:
        result = D(value or '0')
    except InvalidOperation:
        raise ValueError('Ingresá un número válido.') from None
    if not result.is_finite() or not ZERO <= result <= D('999999999999'):
        raise ValueError('Ingresá un número positivo o cero dentro del rango permitido.')
    return result

def money(value):
    value = D(value).quantize(D('.01'), rounding=ROUND_HALF_UP)
    return 'AR$ ' + f'{value:,.2f}'.translate(str.maketrans(',.', '.,'))

FIELDS = {
    'business': ('Nombre de tu taller', ''), 'customer': ('Cliente', ''),
    'piece': ('Nombre de la pieza', ''), 'validity': ('Validez (días)', '7'),
    'customer_phone': ('Teléfono o correo del cliente', ''),
    'customer_address': ('Dirección del cliente', ''),
    'delivery': ('Plazo para este pedido', ''),
    'notes': ('Nota para el cliente', ''), 'quantity': ('Unidades del lote', '1'),
    'hours': ('Horas', '0'), 'minutes': ('Minutos', '0'), 'seconds': ('Segundos', '0'),
    'power': ('Consumo promedio (W)', ''), 'electricity': ('Electricidad (AR$/kWh)', ''),
    'life': ('Vida útil (horas)', ''), 'parts': ('Repuestos previstos (AR$)', ''),
    'machine': ('Compra de la impresora (AR$)', ''), 'risk': ('Recargo por fallos (%)', '5'),
    'extras': ('Insumos extra (AR$)', ''), 'extras_markup': ('Recargo de insumos (%)', '30'),
    'labor': ('Mano de obra (AR$)', ''), 'design': ('Diseño (AR$)', ''),
    'finish': ('Acabado (AR$)', ''), 'pack': ('Embalaje (AR$)', ''),
    'shipping': ('Envío (AR$)', ''), 'factor': ('Multiplicador personalizado', '4'),
}
PRINTER_FIELDS = ('power', 'life', 'parts', 'machine')

def calculate(values, filaments):
    def get(key):
        try:
            return number(values[key])
        except ValueError as error:
            raise ValueError(f'{FIELDS[key][0]}. {error}') from None

    quantity = get('quantity')
    if quantity < 1 or quantity != quantity.to_integral_value():
        raise ValueError('Las unidades del lote deben ser un entero mayor que cero.')
    hours, minutes, seconds = (get(key) for key in ('hours', 'minutes', 'seconds'))
    if minutes >= 60 or seconds >= 60 or any(x != int(x) for x in (hours, minutes, seconds)):
        raise ValueError('Usá horas enteras y minutos y segundos de 0 a 59.')
    duration = hours + (minutes * 60 + seconds) / 3600
    material = ZERO
    for index, row in enumerate(filaments, 1):
        try:
            material += number(row['grams']) * number(row['rate']) / 1000
        except ValueError as error:
            raise ValueError(f'Filamento {index}. {error}') from None
    electricity = get('power') * get('electricity') * duration / 1000
    parts, machine, life = (get(key) for key in ('parts', 'machine', 'life'))
    if (parts or machine) and not life:
        raise ValueError('Ingresá la vida útil para calcular el desgaste y la amortización.')
    wear = parts * duration / life if life else ZERO
    depreciation = machine * duration / life if life else ZERO
    production = material + electricity + wear + depreciation
    risk = production * get('risk') / 100
    labor, design, finish, pack, shipping, extras = (
        get(key) for key in ('labor', 'design', 'finish', 'pack', 'shipping', 'extras')
    )
    base = production + risk + labor + design + finish + pack
    factor = get('factor')
    if factor < 1:
        raise ValueError('El multiplicador debe ser al menos 1.')
    extras_sale = extras * (1 + get('extras_markup') / 100)
    cost = base + extras + shipping
    price = (base * factor + extras_sale + shipping).quantize(D('.01'), rounding=ROUND_HALF_UP)
    lines = [
        ('Filamento', material), ('Electricidad', electricity), ('Desgaste y repuestos', wear),
        ('Amortización de la impresora', depreciation), ('Recargo por fallos', risk),
        ('Mano de obra', labor), ('Diseño', design), ('Acabado', finish),
        ('Embalaje', pack), ('Insumos', extras), ('Envío', shipping),
    ]
    return dict(lines=lines, cost=cost, price=price, unit=price / quantity,
                profit=price - cost, quantity=int(quantity))

class Store:
    def __init__(self, path):
        Path(path).parent.mkdir(parents=True, exist_ok=True)
        self.db = sqlite3.connect(path)
        self.db.execute('''CREATE TABLE IF NOT EXISTS records (
            id INTEGER PRIMARY KEY, kind TEXT NOT NULL, name TEXT NOT NULL,
            day TEXT NOT NULL, payload TEXT NOT NULL,
            UNIQUE(kind, name) ON CONFLICT ABORT)''')
        # Profiles and preferences share the same table; quotes use an internal unique key.
        self.db.execute('''CREATE TABLE IF NOT EXISTS quotes (
            id INTEGER PRIMARY KEY AUTOINCREMENT, day TEXT NOT NULL, payload TEXT NOT NULL)''')
        self.db.commit()

    def save(self, kind, name, data):
        with self.db:
            self.db.execute('''INSERT INTO records(kind,name,day,payload) VALUES(?,?,?,?)
                ON CONFLICT(kind,name) DO UPDATE SET day=excluded.day,payload=excluded.payload''',
                (kind, name, date.today().isoformat(), json.dumps(data, ensure_ascii=False)))

    def list(self, kind):
        rows = self.db.execute('SELECT name,payload FROM records WHERE kind=? ORDER BY name COLLATE NOCASE', (kind,))
        return {name: json.loads(data) for name, data in rows}

    def remove(self, kind, name):
        with self.db:
            self.db.execute('DELETE FROM records WHERE kind=? AND name=?', (kind, name))

    def quote(self, data):
        with self.db:
            return self.db.execute('INSERT INTO quotes(day,payload) VALUES(?,?)',
                                   (date.today().isoformat(), json.dumps(data, ensure_ascii=False))).lastrowid

    def history(self):
        rows = self.db.execute('SELECT id,day,payload FROM quotes ORDER BY id DESC')
        return [(key, day, json.loads(data)) for key, day, data in rows]

    def remove_quote(self, key):
        with self.db:
            self.db.execute('DELETE FROM quotes WHERE id=?', (key,))

def duration_seconds(value):
    match = re.fullmatch(r'(?:(\d+)d\s*)?(?:(\d+)h\s*)?(?:(\d+)m\s*)?(?:(\d+)s)?\s*', value)
    if match and any(match.groups()):
        return sum(int(number or 0) * factor for number, factor in zip(match.groups(), (86400, 3600, 60, 1)))
    raise ValueError('No se pudo leer el tiempo estimado.')

MAX_GCODE = 512 * 1024 * 1024
GCODE_PATTERNS = {
    'new_time': re.compile(r'\btotal estimated time:\s*([^;]+)', re.I),
    'normal_time': re.compile(r'\bestimated printing time\s*\(normal mode\)\s*=\s*([^;]+)', re.I),
    'model_time': re.compile(r'\bmodel printing time:\s*([^;]+)', re.I),
    'total': re.compile(r'\btotal filament used\s*\[g\]\s*=\s*([^;]+)', re.I),
    'weights': re.compile(r'(?:^|;)\s*filament used\s*\[g\]\s*=\s*([^;]+)', re.I),
}

def parse_gcode(stream):
    found = {}
    for raw in stream:
        if not raw.lstrip().startswith(b';'):
            continue
        line = raw.decode('utf-8', errors='replace').strip()
        for key, pattern in GCODE_PATTERNS.items():
            match = pattern.search(line)
            if match:
                found[key] = match[1].strip()
    time = found.get('new_time') or found.get('normal_time') or found.get('model_time')
    weights = found.get('weights') or found.get('total')
    if not time or not weights:
        raise ValueError('El archivo no contiene el tiempo y el peso estimados. Ingresalos a mano o exportá el G-code laminado desde OrcaSlicer.')
    return duration_seconds(time), [(i, number(value)) for i, value in enumerate(weights.split(','), 1)]

def parse_stats(stream):
    data = json.load(stream)
    time = int(number(data['time']))
    weights = [(int(row['id']), number(row['weight'])) for row in data['filaments']]
    return time, weights

def read_orca(path):
    if path.name.lower().endswith('.3mf'):
        with zipfile.ZipFile(path) as package:
            plates = {}
            for member in package.infolist():
                match = re.fullmatch(r'Metadata/plate_(\d+)\.(gcode|statistics\.json)', member.filename, re.I)
                if match:
                    plates.setdefault(int(match[1]), {})[match[2].lower()] = member
            if not plates:
                raise ValueError('Exportá un .gcode.3mf laminado. El archivo no contiene placas listas para imprimir.')
            results = {}
            errors = []
            for plate, members in sorted(plates.items()):
                for extension, parser, limit in (
                    ('statistics.json', parse_stats, 2 * 1024 * 1024),
                    ('gcode', parse_gcode, MAX_GCODE),
                ):
                    member = members.get(extension)
                    if member is None:
                        continue
                    try:
                        if member.file_size > limit:
                            raise ValueError('El archivo supera el tamaño admitido.')
                        with package.open(member) as stream:
                            results[f'Placa {plate}'] = checked(parser(stream))
                        break
                    except (ValueError, KeyError, TypeError, OverflowError) as error:
                        errors.append(str(error))
                else:
                    raise ValueError(f'Placa {plate}. {errors[-1]}') from None
            return results
    if path.stat().st_size > MAX_GCODE:
        raise ValueError('El archivo supera el tamaño admitido (512 MiB).')
    with path.open('rb') as stream:
        return {'Archivo': checked(parse_gcode(stream))}

def checked(stats):
    time, weights = stats
    weights = [(index, value) for index, value in weights if value > 0]
    if not time or not weights:
        raise ValueError('El archivo debe contener un tiempo y un peso mayores que cero.')
    return time, weights
