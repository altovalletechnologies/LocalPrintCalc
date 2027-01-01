# LocalPrintCalc · Taller 3D

Aplicación de escritorio para cotizar impresiones 3D FDM en pesos argentinos. Funciona sin conexión y guarda los datos en SQLite en la computadora.

- Cálculo por pieza y por lote con desglose de costos y multiplicador de venta.
- Carga manual e importación de tiempo y peso desde archivos laminados `.gcode` y `.gcode.3mf` de OrcaSlicer que incluyan esos datos.
- Perfiles de impresoras y materiales, productos guardados e historial de presupuestos.
- Plantilla PDF A4 con logo, colores, textos de pago y contacto, y vista previa.
- Temas claro, oscuro y del sistema.

[Ver un presupuesto de ejemplo con datos ficticios](docs/ejemplo-presupuesto.pdf).

## Ejecutar desde el código

Probado en Ubuntu 26.04.1 LTS. Instalá las dependencias de escritorio y abrí la aplicación con Python del sistema.

```sh
sudo apt install python3 python3-gi python3-cairo gir1.2-gdkpixbuf-2.0 gir1.2-gtk-4.0 gir1.2-adw-1 fonts-dejavu-core
/usr/bin/python3 src/app.py
```

## Compilar e instalar el paquete

```sh
./build-deb.sh
sudo apt install ./dist/taller-3d_1.1.0_all.deb
```

Buscá **Taller 3D** en el menú de aplicaciones o ejecutá `taller-3d` en una terminal.

## Datos locales

La base se guarda en `$XDG_DATA_HOME/taller-3d/taller.sqlite3`. Si no configuraste esa variable, queda en `~/.local/share/taller-3d/taller.sqlite3`. Incluye perfiles, presupuestos, productos, el borrador y la plantilla PDF.

## Licencia

[MIT](LICENSE).
