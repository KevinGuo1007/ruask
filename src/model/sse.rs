use std::error::Error;
use std::io::BufRead;

use super::ModelError;

pub(super) struct Event {
    pub name: String,
    pub data: String,
}

// Frame complete SSE events before either protocol interprets their JSON payload.
pub(super) fn read_event(reader: &mut impl BufRead) -> Result<Event, Box<dyn Error>> {
    let mut name = String::new();
    let mut data = Vec::new();
    loop {
        let mut line = String::new();
        if reader
            .read_line(&mut line)
            .map_err(|error| ModelError::stream_read(&error))?
            == 0
        {
            return Err(ModelError::stream_ended().into());
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            let payload = data.join("\n");
            if !payload.trim().is_empty() {
                return Ok(Event {
                    name,
                    data: payload,
                });
            }
            data.clear();
            name.clear();
        } else if let Some((field, value)) = line.split_once(':') {
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "event" => name = value.to_owned(),
                "data" => data.push(value.to_owned()),
                _ => {}
            }
        }
    }
}
