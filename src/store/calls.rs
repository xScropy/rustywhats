//! The list of calls made and received.

use rusqlite::params;

use super::people::Person;
use super::sync::canonical;
use super::{Result, Store};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i64)]
pub enum Outcome {
    Missed = 0,
    Answered = 1,
    Declined = 2,
    /// Dealt with on another of your devices.
    Elsewhere = 3,
    NoAnswer = 4,
}

impl Outcome {
    fn from_column(value: i64) -> Self {
        match value {
            1 => Self::Answered,
            2 => Self::Declined,
            3 => Self::Elsewhere,
            4 => Self::NoAnswer,
            _ => Self::Missed,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewCall {
    pub id: String,
    pub jid: String,
    pub incoming: bool,
    pub video: bool,
    pub time: i64,
    pub seconds: i64,
    pub outcome: Outcome,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub person: Person,
    pub incoming: bool,
    pub video: bool,
    pub time: i64,
    pub seconds: i64,
    pub outcome: Outcome,
}

impl Store {
    /// Notes how a call ended. Hearing of the same call again, as from
    /// another device, never turns an answered call into a missed one.
    pub fn log_call(&mut self, call: &NewCall) -> Result<()> {
        let jid = canonical(&self.connection, &call.jid)?;
        self.connection.execute(
            "INSERT INTO calls (id, jid, incoming, video, time, seconds, outcome) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (id) DO UPDATE SET seconds = excluded.seconds, outcome = excluded.outcome WHERE outcome <> 1",
            params![call.id, jid, call.incoming, call.video, call.time, call.seconds, call.outcome as i64],
        )?;
        Ok(())
    }

    /// The latest first.
    pub fn calls(&self, limit: u32) -> Result<Vec<Call>> {
        let rows: Vec<(String, Call)> = self
            .connection
            .prepare_cached("SELECT jid, incoming, video, time, seconds, outcome FROM calls ORDER BY time DESC LIMIT ?1")?
            .query_map([limit], |row| {
                let call = Call {
                    person: Person::default(),
                    incoming: row.get(1)?,
                    video: row.get(2)?,
                    time: row.get(3)?,
                    seconds: row.get(4)?,
                    outcome: Outcome::from_column(row.get(5)?),
                };
                Ok((row.get(0)?, call))
            })?
            .collect::<Result<_>>()?;
        rows.into_iter().map(|(jid, call)| Ok(Call { person: self.caller(&jid)?, ..call })).collect()
    }
}
