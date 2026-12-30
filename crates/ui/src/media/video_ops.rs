//! Video probing, frame streaming, trimming, and rendering.
//!
//! The viewer's video behavior is grouped into child modules by responsibility: probing and
//! metadata (`probe`), frame extraction and saving (`frame`), stream playback and clip export
//! (`playback`), clip selection and timeline interaction (`trim`), and the play, trim, and body
//! controls (`render`).

mod frame;
mod playback;
mod probe;
mod render;
mod trim;
