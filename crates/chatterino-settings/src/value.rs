//! Conversion between Rust values and the JSON that pajlada/settings
//! (the C++ settings library) reads and writes.

use serde_json::Value;

/// A type a setting can hold.
///
/// `from_json` is lenient in the same ways as pajlada's `Deserialize`
/// specializations: a bool may be stored as the int 1 or 0, and an int as a
/// double. A value that can't be read falls back to the default.
pub trait SettingValue: Clone + PartialEq {
    fn from_json(value: &Value) -> Option<Self>;
    fn to_json(&self) -> Value;
}

impl SettingValue for bool {
    fn from_json(value: &Value) -> Option<Self> {
        match value {
            Value::Bool(b) => Some(*b),
            // pajlada: an int 1 is true, any other int is false.
            Value::Number(n) => n.as_i64().map(|n| n == 1),
            _ => None,
        }
    }
    fn to_json(&self) -> Value {
        Value::Bool(*self)
    }
}

impl SettingValue for i32 {
    fn from_json(value: &Value) -> Option<Self> {
        match value {
            Value::Number(n) => n
                .as_i64()
                .map(|n| n.clamp(i32::MIN.into(), i32::MAX.into()) as i32)
                .or_else(|| n.as_f64().map(|f| f as i32)),
            Value::Bool(b) => Some(i32::from(*b)),
            _ => None,
        }
    }
    fn to_json(&self) -> Value {
        Value::from(*self)
    }
}

/// `FloatSetting` in C++. Stored as a double, like rapidjson does.
impl SettingValue for f32 {
    fn from_json(value: &Value) -> Option<Self> {
        match value {
            Value::Number(n) => n.as_f64().map(|f| f as f32),
            _ => None,
        }
    }
    fn to_json(&self) -> Value {
        Value::from(f64::from(*self))
    }
}

/// `DoubleSetting` in C++.
impl SettingValue for f64 {
    fn from_json(value: &Value) -> Option<Self> {
        value.as_f64()
    }
    fn to_json(&self) -> Value {
        Value::from(*self)
    }
}

impl SettingValue for String {
    fn from_json(value: &Value) -> Option<Self> {
        value.as_str().map(str::to_owned)
    }
    fn to_json(&self) -> Value {
        Value::String(self.clone())
    }
}

/// `QStringList` and `std::vector<QString>`: a JSON array of strings.
impl SettingValue for Vec<String> {
    fn from_json(value: &Value) -> Option<Self> {
        value.as_array().map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
    }
    fn to_json(&self) -> Value {
        Value::Array(self.iter().cloned().map(Value::String).collect())
    }
}

/// `QSize`, stored as `{"width": w, "height": h}`
/// (`util/RapidJsonSerializeQSize.hpp`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

impl SettingValue for Size {
    fn from_json(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        Some(Self {
            width: i32::from_json(obj.get("width")?)?,
            height: i32::from_json(obj.get("height")?)?,
        })
    }
    fn to_json(&self) -> Value {
        serde_json::json!({ "width": self.width, "height": self.height })
    }
}

/// A timeout button (`std::pair<QString, int>`), stored by pajlada as a
/// two-element array `["m", 5]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeoutButton {
    pub unit: String,
    pub amount: i32,
}

impl SettingValue for Vec<TimeoutButton> {
    fn from_json(value: &Value) -> Option<Self> {
        let items = value.as_array()?;
        Some(
            items
                .iter()
                .filter_map(|item| {
                    let pair = item.as_array()?;
                    Some(TimeoutButton {
                        unit: pair.first()?.as_str()?.to_owned(),
                        amount: i32::from_json(pair.get(1)?)?,
                    })
                })
                .collect(),
        )
    }
    fn to_json(&self) -> Value {
        Value::Array(
            self.iter()
                .map(|b| serde_json::json!([b.unit, b.amount]))
                .collect(),
        )
    }
}
