// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Station segments and header mapping (`src/convrnx.c:512-629`, `949-989`).

use rtklib2_core::coord::{EcefPosition, EcefVector, ecef_to_enu, ecef_to_geodetic};
use rtklib2_core::time::Time;

use super::options::{HeaderFields, add_comment};
use crate::rinex::ObsHeader;
use crate::rtcm3::{DeltaType, StationInfo};

#[derive(Clone, Debug, PartialEq)]
struct Segment {
    id: u16,
    start: Time,
    end: Time,
    station: StationInfo,
}

/// Oldest first; C's linked list visits these segments newest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct StationList(Vec<Segment>);

impl StationList {
    /// Complete epochs include empty ones; a changed active ID starts a new segment.
    pub(super) fn update(&mut self, id: u16, time: Time) {
        if let Some(last) = self.0.last_mut()
            && last.id == id
        {
            last.end = time;
            return;
        }
        self.0.push(Segment {
            id,
            start: time,
            end: time,
            station: StationInfo::default(),
        });
    }

    /// Type 5 updates only current segment with matching active ID. Earlier metadata
    /// never fills a later-created segment retroactively.
    pub(super) fn update_info(&mut self, id: u16, station: &StationInfo) {
        if let Some(last) = self.0.last_mut()
            && last.id == id
        {
            last.station = station.clone();
        }
    }

    pub(super) fn initial_fields(
        &self,
        options: &HeaderFields,
        start: Option<Time>,
        fallback: &StationInfo,
    ) -> HeaderFields {
        let mut fields = options.clone();
        let mut index = self.0.len().saturating_sub(1);
        while index > 0 && !start.is_some_and(|start| self.0[index - 1].end < start) {
            index -= 1;
        }
        let selected = self
            .0
            .get(index)
            .filter(|segment| segment.station.station_id.is_some());
        if selected.is_some() && self.0.len() > 1 {
            add_comment(
                &mut fields.comments,
                &format!(
                    "{:>5}  {:>22}  {:>22}",
                    "STAID", "TIME OF FIRST OBS", "TIME OF LAST OBS"
                ),
            );
            for segment in self.0.iter().rev() {
                add_comment(
                    &mut fields.comments,
                    &format!(
                        " {:04}  {}  {}",
                        segment.id,
                        segment.start.format(2),
                        segment.end.format(2)
                    ),
                );
            }
        }
        apply_station(
            &mut fields,
            selected.map_or(fallback, |segment| &segment.station),
        );
        fields
    }

    /// C's newest-to-oldest search keeps replacing its match; oldest qualifying
    /// repeated-ID segment wins (`src/convrnx.c:949-951`).
    pub(super) fn event_header(
        &self,
        id: u16,
        time: Time,
        template: &ObsHeader,
    ) -> Option<ObsHeader> {
        let station = &self
            .0
            .iter()
            .find(|segment| segment.id == id && time <= segment.end)?
            .station;
        let mut fields = HeaderFields::default();
        apply_station(&mut fields, station);
        let mut header = template.clone();
        header.marker_name = fields.marker_name;
        header.receiver = fields.receiver;
        header.antenna = [fields.antenna[0].clone(), fields.antenna[1].clone()];
        header.approx_position = fields
            .approx_position
            .unwrap_or(EcefPosition::from_raw([0.0; 3]));
        header.antenna_delta = fields.antenna_delta;
        Some(header)
    }
}

/// Same norm-positive test as C; NaN does not count as a position or delta.
fn nonzero(values: &[f64; 3]) -> bool {
    values.iter().map(|value| value * value).sum::<f64>() > 0.0
}

fn apply_station(fields: &mut HeaderFields, station: &StationInfo) {
    if fields.marker_name.is_empty()
        && fields.marker_number.is_empty()
        && fields.marker_type.is_empty()
    {
        fields.marker_name = station
            .station_id
            .map(|id| format!("{id:04}"))
            .unwrap_or_default();
    }
    if fields.receiver.iter().all(String::is_empty) {
        fields.receiver = [
            station.receiver_serial.clone(),
            station.receiver_type.clone(),
            station.receiver_version.clone(),
        ];
    }
    if fields.antenna.iter().all(String::is_empty) {
        fields.antenna = [
            station.antenna_serial.clone(),
            station.antenna_descriptor.clone(),
            if station.antenna_setup == 0 {
                String::new()
            } else {
                station.antenna_setup.to_string()
            },
        ];
    }
    if nonzero(station.position.as_array()) {
        fields.approx_position = Some(station.position);
    }
    if nonzero(&fields.antenna_delta) {
        return;
    }
    if nonzero(&station.delta) {
        let enu = match station.delta_type {
            DeltaType::Enu => station.delta,
            DeltaType::Xyz if nonzero(station.position.as_array()) => ecef_to_enu(
                &ecef_to_geodetic(&station.position),
                &EcefVector::from_raw(station.delta),
            )
            .into_array(),
            DeltaType::Xyz => return,
        };
        fields.antenna_delta = [enu[2], enu[0], enu[1]];
    } else {
        fields.antenna_delta = [station.antenna_height, 0.0, 0.0];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn third_antenna_piece_and_coordinate_delta_follow_c_mapping() {
        // Source rules only: src/convrnx.c:572-603. RTCM station messages give
        // zero delta, so this direct mapping check claims no recorded delta case.
        let station = StationInfo {
            antenna_descriptor: "TYPE".into(),
            position: EcefPosition::from_raw([rtklib2_core::consts::RE_WGS84, 0.0, 0.0]),
            delta_type: DeltaType::Xyz,
            delta: [1.0, 2.0, 3.0],
            antenna_height: 9.0,
            ..StationInfo::default()
        };
        let mut fields = HeaderFields::default();
        fields.antenna[2] = "7".into();
        apply_station(&mut fields, &station);
        assert_eq!(fields.antenna, ["", "", "7"]);
        assert_eq!(fields.antenna_delta, [1.0, 2.0, 3.0]);
        let mut enu = station.clone();
        enu.delta_type = DeltaType::Enu;
        enu.delta = [2.0, 3.0, 1.0];
        let mut fields = HeaderFields::default();
        apply_station(&mut fields, &enu);
        assert_eq!(fields.antenna_delta, [1.0, 2.0, 3.0]);
        fields.antenna_delta = [4.0, 0.0, 0.0];
        apply_station(&mut fields, &enu);
        assert_eq!(fields.antenna_delta, [4.0, 0.0, 0.0]);
        let mut no_position = station;
        no_position.position = EcefPosition::from_raw([0.0; 3]);
        let mut fields = HeaderFields::default();
        apply_station(&mut fields, &no_position);
        assert_eq!(fields.antenna_delta, [0.0; 3], "XYZ delta needs position");
    }
}
