# Portapapeles de archivos en Linux

Cajonera publica una oferta de archivos con Rune 45c195d y lee el portapapeles del sistema al pegar desde el teclado o menú. Al perder la selección se despierta la aplicación y se retiran las marcas de corte. Solo se mueve si la oferta propia sigue vigente y coinciden las rutas. Desde otro proceso se copia. Un cambio de panel, directorio o revisión local durante la lectura descarta el resultado.

Probar con carpetas temporales: copiar nombres con espacios y tildes en ambos sentidos con Dolphin; repetir desde Capturador; cortar dentro de Cajonera, sustituir la selección desde Dolphin y confirmar que ya no se mueve el original. Pegar texto no debe reutilizar rutas anteriores. El menú permite pedir el contenido externo aunque el contador local esté a cero.
