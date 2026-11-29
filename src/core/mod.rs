//! UI-independent core: data model, storage, media processing. Unit-tested on Linux with the real ffmpeg.
pub mod autocut;
pub mod decode;
pub mod download;
pub mod library;
pub mod media;
pub mod render;
pub mod search;
pub mod segments;
pub mod model;
pub mod mpv;
pub mod preview;
pub mod reference;
pub mod layout;
pub mod store;
pub mod tasks;
pub mod timeline;
pub mod update;
