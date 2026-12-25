//! A stored route record that a later release wrote (GW-I-604): after a way back, its settings this release doesn't know
//! are left out and named, so one of them never keeps the gateway from starting. Everything else stays as strict as
//! what an administrator sends: a known setting's unknown value, and any part of the credential's placement.
use serde::de::{Deserialize, Deserializer, Error as _, Visitor, value::Error};
use serde_json::Value;

use crate::{Reasoning, RouteConfig};

impl RouteConfig {
    /// The record in `document` without the settings this release doesn't know, and their names in order; one inside the
    /// reasoning mapping as `reasoning.<name>`.
    ///
    /// # Errors
    /// The record isn't a route's for another reason.
    pub fn from_stored(mut document: Value) -> Result<(Self, Vec<String>), serde_json::Error> {
        let mut unknown = leave_out(&mut document, field_names::<Self>(), "");
        if let Some(reasoning) = document.get_mut("reasoning") {
            unknown.extend(leave_out(
                reasoning,
                field_names::<Reasoning>(),
                "reasoning.",
            ));
        }
        Ok((serde_json::from_value(document)?, unknown))
    }
}

/// Removes what isn't in `known` from `record`, and names it after `prefix`.
fn leave_out(record: &mut Value, known: &[&str], prefix: &str) -> Vec<String> {
    let Some(fields) = record.as_object_mut() else {
        return Vec::new();
    };
    let mut unknown = Vec::new();
    fields.retain(|name, _| {
        let keep = known.contains(&name.as_str());
        if !keep {
            unknown.push(format!("{prefix}{name}"));
        }
        keep
    });
    unknown
}

/// The field names `T` declares, asked of `T` itself, so a new setting needs no list of its own.
fn field_names<'de, T: Deserialize<'de>>() -> &'static [&'static str] {
    let mut names: &'static [&'static str] = &[];
    // It always ends in an error: only the names are wanted.
    drop(T::deserialize(Names(&mut names)));
    names
}

/// Notes the fields a struct asks for, and gives it nothing.
struct Names<'a>(&'a mut &'static [&'static str]);

impl<'de> Deserializer<'de> for Names<'_> {
    type Error = Error;

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        fields: &'static [&'static str],
        _visitor: V,
    ) -> Result<V::Value, Error> {
        *self.0 = fields;
        Err(Error::custom("only the names"))
    }

    fn deserialize_any<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Error> {
        Err(Error::custom("not a struct"))
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit unit_struct
        newtype_struct seq tuple tuple_struct map enum identifier ignored_any
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn stored() -> Value {
        json!({"name": "m", "protocol": "openai_chat", "base_url": "https://models.example/v1", "model": "m",
               "auth": {"kind": "bearer"}, "key_ref": "secrets/k", "hearing": true,
               "reasoning": {"field": "effort", "allowed": ["low"], "default": "low"}})
    }

    // TEST: GW-I-604
    #[test]
    fn gw_i_604_a_records_unknown_settings_are_left_out_and_named() -> Result<(), serde_json::Error>
    {
        let (known, unknown) = RouteConfig::from_stored(stored())?;
        assert!(unknown.is_empty(), "{unknown:?}");
        assert_eq!(known, serde_json::from_value(stored())?);
        assert!(known.hearing, "a known setting is never left out");

        let mut later = stored();
        later["later"] = json!({"any": "shape"});
        later["reasoning"]["part"] = json!(1);
        let (config, unknown) = RouteConfig::from_stored(later)?;
        assert_eq!(unknown, ["later", "reasoning.part"]);
        assert_eq!(config, known);
        Ok(())
    }

    // TEST: GW-I-604
    #[test]
    fn gw_i_604_everything_else_stays_strict() {
        for (pointer, value) in [
            ("/protocol", json!("a_later_protocol")),
            ("/auth", json!({"kind": "bearer", "part": "x"})),
            ("/vision", json!("yes")),
        ] {
            let mut record = stored();
            record[pointer.trim_start_matches('/')] = value;
            assert!(RouteConfig::from_stored(record).is_err(), "{pointer}");
        }
        assert!(RouteConfig::from_stored(json!("text")).is_err());
    }
}
