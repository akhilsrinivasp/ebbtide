//! JSON-in, JSON-out binding of the engine for the extension's background page.

use ebbtide_core::{Engine, Event, Scope, Settings, State, Trigger, World};
use serde::{de::DeserializeOwned, Serialize};
use wasm_bindgen::prelude::*;

fn parse<T: DeserializeOwned>(json: &str) -> Result<T, JsError> {
    Ok(serde_json::from_str(json)?)
}

fn dump<T: Serialize>(value: &T) -> Result<String, JsError> {
    Ok(serde_json::to_string(value)?)
}

#[wasm_bindgen]
pub struct Ebbtide(Engine);

#[wasm_bindgen]
impl Ebbtide {
    /// Unreadable saved data, say from an older version, means starting fresh
    /// rather than failing to start.
    #[wasm_bindgen(constructor)]
    pub fn new(
        settings: Option<String>,
        state: Option<String>,
        previous_session: Option<String>,
        now: f64,
    ) -> Ebbtide {
        fn load<T: DeserializeOwned>(json: Option<String>) -> Option<T> {
            json.and_then(|s| serde_json::from_str(&s).ok())
        }
        Ebbtide(Engine::new(
            load::<Settings>(settings).unwrap_or_default(),
            load::<State>(state),
            load(previous_session),
            now as i64,
        ))
    }

    pub fn handle(&mut self, event: &str, now: f64) -> Result<(), JsError> {
        self.0.handle(parse::<Event>(event)?, now as i64);
        Ok(())
    }

    pub fn evaluate(&mut self, world: &str, now: f64) -> Result<String, JsError> {
        dump(&self.0.evaluate(&parse::<World>(world)?, now as i64))
    }

    pub fn plan(
        &mut self,
        world: &str,
        trigger: &str,
        scope: &str,
        now: f64,
    ) -> Result<String, JsError> {
        let (world, trigger, scope) = (
            parse::<World>(world)?,
            parse::<Trigger>(trigger)?,
            parse::<Scope>(scope)?,
        );
        dump(&self.0.plan(&world, &trigger, &scope, now as i64))
    }

    /// Validates, applies and returns the settings as they took effect.
    #[wasm_bindgen(js_name = setSettings)]
    pub fn set_settings(&mut self, settings: &str) -> Result<String, JsError> {
        self.0.settings = parse::<Settings>(settings)?.sanitized();
        dump(&self.0.settings)
    }

    pub fn settings(&self) -> Result<String, JsError> {
        dump(&self.0.settings)
    }

    pub fn state(&self) -> Result<String, JsError> {
        dump(self.0.state())
    }

    pub fn session(&self) -> Result<String, JsError> {
        dump(self.0.current_session())
    }
}
