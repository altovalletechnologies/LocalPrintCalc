![LocalPrintCalc. Presupuestos de impresión 3D para Ubuntu, con importación de OrcaSlicer y exportación en PDF.](docs/media/portada.webp)

# LocalPrintCalc

**Calculá cuánto te cuesta imprimir una pieza y entregá un presupuesto con tu marca.** LocalPrintCalc es una app de escritorio para Ubuntu pensada para quienes cotizan trabajos de impresión 3D con filamento (FDM). Funciona sin conexión, calcula en pesos argentinos y guarda tus datos en tu computadora.

**[Descargar para Ubuntu (.deb)](https://github.com/altovalletechnologies/LocalPrintCalc/releases/latest)** · **[Ver presupuesto de ejemplo](docs/ejemplo-presupuesto.pdf)** · **[Sugerir una mejora o reportar un error](https://github.com/altovalletechnologies/LocalPrintCalc/issues/new)**

## De la pieza al presupuesto

1. **Cargá el trabajo.** Ingresá el tiempo y el peso a mano, o importalos de un `.gcode` o `.gcode.3mf` laminado en OrcaSlicer. Indicá el precio por kilo de cada filamento y cuántas piezas hay en el lote.
2. **Definí cuánto cobrar.** Sumá filamento, electricidad, desgaste, amortización y un recargo por fallos. Si corresponde, agregá insumos, mano de obra, diseño, acabado, embalaje y envío. Elegí un multiplicador y revisá el costo y el precio de venta del lote y de cada unidad.
3. **Entregá el presupuesto.** Cargá los datos del cliente y exportá un PDF A4. Desde **Personalizar PDF** podés editar el logo, los colores, el plazo, las condiciones y los datos de pago y contacto, con una vista previa en vivo.

![Calculadora en tema oscuro con el costo estimado, la ganancia y el precio final de un lote de tres piezas.](docs/media/calculadora.webp)

## Un PDF con tu identidad

Guardá una plantilla para reutilizarla en tus próximas cotizaciones. La app también guarda perfiles de impresoras y filamentos, productos y presupuestos anteriores. La interfaz tiene tema claro, oscuro y del sistema.

![Editor de plantilla PDF con campos de personalización a la izquierda y una vista previa A4 a la derecha.](docs/media/personalizar-pdf.webp)

## Instalación

Probado en **Ubuntu 26.04.1 LTS**.

1. Descargá el archivo `.deb` de la [última versión](https://github.com/altovalletechnologies/LocalPrintCalc/releases/latest).
2. Abrilo con el instalador de Ubuntu. Si preferís la terminal, ejecutá el siguiente comando en la carpeta donde descargaste el archivo:

   ```sh
   sudo apt install ./localprintcalc_1.1.1_all.deb
   ```

3. Buscá **LocalPrintCalc** en el menú de aplicaciones.

> Para importar desde OrcaSlicer, exportá el archivo ya laminado. La app lee las estimaciones de tiempo y peso que OrcaSlicer guarda en el archivo.

## Código y compilación

La interfaz usa **Python, GTK 4 y libadwaita**. Los datos se guardan en **SQLite** y los PDF se generan con **Cairo**.

```sh
git clone https://github.com/altovalletechnologies/LocalPrintCalc.git
cd LocalPrintCalc
sudo apt install python3 python3-gi python3-cairo gir1.2-gdkpixbuf-2.0 gir1.2-gtk-4.0 gir1.2-adw-1 fonts-dejavu-core
/usr/bin/python3 src/app.py
```

Para generar tu propio instalador, ejecutá `./build-deb.sh`. El paquete queda en `dist/`.

<details>
<summary>¿Dónde se guardan mis datos?</summary>

La base de datos está en `~/.local/share/taller-3d/taller.sqlite3` o, si configuraste `XDG_DATA_HOME`, en `$XDG_DATA_HOME/taller-3d/taller.sqlite3`. Incluye los perfiles, productos, presupuestos, el borrador y la plantilla de PDF.

</details>

## Participá

¿Tenés una recomendación, una idea de mejora o encontraste un error? [Abrí un issue en GitHub](https://github.com/altovalletechnologies/LocalPrintCalc/issues/new) para contarnos.

- **Ideas y sugerencias.** Contanos qué te gustaría mejorar y cómo te ayudaría al usar la app.
- **Reportes de errores.** Incluí tu versión de Ubuntu, la versión de LocalPrintCalc y los pasos para reproducir el problema.

El equipo de **Alto Valle Technologies** revisa los issues y se encarga del mantenimiento y de implementar los cambios en el código del proyecto.

Publicado por **Alto Valle Technologies** bajo la [licencia MIT](LICENSE).
