//! The AI service's API keys, in the keychain beside the connections' passwords, and asking with them.

use std::sync::Arc;

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{App, Global, Task};
use kagi_core::{
    AnswerPiece, AssistantSettings, Error, MemorySecrets, Result, SecretRef, SecretStore,
};

use crate::{platform::assistant, state::app_settings};

/**
 * The connections' own store, never a second one: on macOS every secret is in one entry, which
 * two stores would write over each other.
 */
struct Keys(Arc<dyn SecretStore>);

impl Global for Keys {}

impl Default for Keys {
    fn default() -> Self {
        Self(Arc::new(MemorySecrets::default()))
    }
}

/// Keeps the keys in `secrets`, the connections' store.
pub fn init(secrets: Arc<dyn SecretStore>, cx: &mut App) {
    cx.set_global(Keys(secrets));
}

/// The key saved under `entry`, if there is one.
pub fn saved_key(entry: SecretRef, cx: &mut App) -> Task<Result<Option<String>>> {
    let secrets = cx.default_global::<Keys>().0.clone();
    cx.background_executor()
        .spawn(async move { secrets.get(&entry) })
}

/// Saves `key` under `entry`, or removes the one there.
pub fn set_key(entry: SecretRef, key: Option<String>, cx: &mut App) -> Task<Result<()>> {
    let secrets = cx.default_global::<Keys>().0.clone();
    cx.background_executor().spawn(async move {
        match key {
            Some(key) => secrets.set(&entry, &key),
            None => secrets.delete(&entry),
        }
    })
}

/// The names of the models the service set up lists.
pub fn models(cx: &mut App) -> Task<Result<Vec<String>>> {
    let service = app_settings::current(cx).assistant.clone();
    let secrets = cx.default_global::<Keys>().0.clone();
    cx.background_executor()
        .spawn(async move { with_key(&service, &*secrets, |key| assistant::models(&service, key)) })
}

/// How many tokens the model set up reads at once, if its service says.
pub fn context_length(cx: &mut App) -> Task<Option<u64>> {
    let service = app_settings::current(cx).assistant.clone();
    let secrets = cx.default_global::<Keys>().0.clone();
    cx.background_executor().spawn(async move {
        let length = |key: Option<&str>| Ok(assistant::context_length(&service, key));
        with_key(&service, &*secrets, length).unwrap_or_default()
    })
}

/**
 * What `ask` gives with `service`'s key, if one is saved. A local model needs none, so a keychain
 * out of reach is only told should the service fail.
 */
fn with_key<T>(
    service: &AssistantSettings,
    secrets: &dyn SecretStore,
    ask: impl FnOnce(Option<&str>) -> Result<T>,
) -> Result<T> {
    let key = service
        .key_entry()
        .map_or(Ok(None), |entry| secrets.get(&entry));
    ask(key.as_ref().ok().and_then(Option::as_deref)).map_err(|error| match key {
        Err(unread) => Error::Connection(format!("{error}. {unread}")),
        Ok(_) => error,
    })
}

/// Sends the first of `requests` to the service set up, and each next, which asks with less, if the model can't read the one before; the answer's pieces arrive until it ends or the receiver is dropped.
pub fn ask(requests: Vec<String>, cx: &mut App) -> UnboundedReceiver<Result<AnswerPiece>> {
    let service = app_settings::current(cx).assistant.clone();
    let secrets = cx.default_global::<Keys>().0.clone();
    let (tell, answer) = unbounded();
    let work = move || {
        let listener = tell.clone();
        let stopped = move || listener.is_closed();
        let asked = with_key(&service, &*secrets, |key| {
            assistant::ask(&service, key, &requests, stopped, |piece| {
                tell.unbounded_send(Ok(piece)).ok();
            })
        });
        if let Err(error) = asked {
            tell.unbounded_send(Err(error)).ok();
        }
    };
    if cfg!(test) {
        // GPUI's test scheduler takes no wakes from other threads.
        cx.background_executor()
            .spawn(async move { work() })
            .detach();
    } else {
        /*
         * A thread of its own: a model can think for minutes, and the executor's few threads run
         * the queries. Should none start, `tell` is dropped and the answer ends there.
         */
        let _ = std::thread::Builder::new()
            .name("kagi-assistant".into())
            .spawn(work);
    }
    answer
}
