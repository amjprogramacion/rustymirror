# RustyMirror · Guía para Codex

## Preferencias del mantenedor

- **Nunca crees commits en este repositorio.** El mantenedor hace todos los commits, incluidos los de merge. Deja los cambios en el árbol de trabajo y respeta lo que ya esté preparado en el índice.
- **Si te piden un título para un commit, responde únicamente con el título.** Una sola línea de texto plano, sin comillas, Markdown, introducción, descripción ni alternativas. Usa el inglés y el estilo del historial, por ejemplo `fix: restore the metadata date range`. Una petición de título solo requiere una respuesta de texto.
- Responde en español. La interfaz y el README están en inglés. Conserva ese idioma al editarlos salvo indicación expresa.
- Limita los cambios de rama, las subidas de versión, las etiquetas y los pushes a peticiones explícitas. Si se pide una mejora «antes de mergear a master y subir versión», la tarea es la mejora.

## Dónde trabajar

RustyMirror es una aplicación de escritorio con Vue 3, Pinia y Vite en la interfaz y Rust con Tauri 2 en el backend. Cada herramienta tiene su propia vista, store e historial de escaneos.

| Herramienta | Puntos de entrada | Comportamiento que conviene conservar |
| --- | --- | --- |
| Buscador de duplicados | [duplicates.js](src/store/duplicates.js) · [scanner/](src-tauri/src/scanner/) | Agrupa por contenido, similitud visual o marca de tiempo en el nombre. La selección de copias respeta el original y los grupos revisados. |
| Editor de metadatos | [SidebarMeta.vue](src/components/SidebarMeta.vue) · [metadata.js](src/store/metadata.js) · [metadata.rs](src-tauri/src/metadata.rs) | Las tarjetas, el orden y los filtros comparten `metadataDate` de [formatters.js](src/utils/formatters.js). Se usa la fecha de captura y, si falta, la de modificación. **Without date** bloquea y vacía ambos selectores mientras está activo y recupera el rango al desactivarlo. |
| Organizador | [organizer.js](src/store/organizer.js) · [organizer.rs](src-tauri/src/organizer.rs) | El usuario ordena las fuentes de fecha y previsualiza los renombrados, movimientos y cambios de fecha antes de aplicarlos. |

SQLite guarda los hashes del escaneo. Las conversiones JPEG de HEIC, HEIF y AVIF se reutilizan desde la caché en disco. ExifTool lee y escribe los metadatos. Para formatos admitidos, instalación y compilación, consulta el [README](README.md).

## Versiones y comprobaciones

- La versión del proyecto está en [package.json](package.json). Los scripts npm de desarrollo, compilación y Tauri ejecutan [sync-version.js](scripts/sync-version.js), que también actualiza manifiestos y lockfiles.
- Para comprobar solo la compilación del frontend con las dependencias ya instaladas, ejecuta `node node_modules/vite/bin/vite.js build`. Así puedes verificar un cambio de interfaz aunque el mantenedor esté ajustando las versiones.
- El [flujo de publicación](.github/workflows/release.yml) genera los paquetes para Windows x64 y macOS con Apple silicon al subir una etiqueta de versión.
