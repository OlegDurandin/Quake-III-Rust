//! Bot AI: characters, chat, goals, movement, weapons and elementary
//! actions.
//!
//! Port of `code/botlib/be_ai_*.c` and `be_ea.c`. Each C `BotFoo`
//! function is a `Botlib::bot_foo` method in the module of its C file;
//! each module keeps its state (the C per-handle arrays and statics) in a
//! field of [`crate::Botlib`].

pub mod character;
pub mod chat;
pub mod ea;
pub mod genetic;
pub mod goal;
pub mod movement;
pub mod weapon;
pub mod weight;
