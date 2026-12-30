//! Image and SVG editing, zooming, cropping, and rendering.
//!
//! Loading and decoding live in [`decode`]; the downscaled preview and the brightness,
//! contrast, and saturation adjustments in [`adjustments`]; destructive raster edits in
//! [`edits`]; writing the file back in [`save`]; the zoom and pan viewport in [`zoom`];
//! crop interaction in [`crop`]; and the toolbar and canvas in [`controls`] and [`body`].

mod adjustments;
mod body;
mod controls;
mod crop;
mod decode;
mod edits;
mod save;
mod zoom;
