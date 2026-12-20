//! Made-up upload order and epoch tests. Full `Navigation` is the old store oracle.
//! Checks show equal selection and state bits, not independent signal accuracy.

use super::*;

// C windows: src/rtklib.h:262-267, with src/ephemeris.c:442-446 margins.
const WINDOWS: [(&str, f64); 6] = [
    ("G01", 7201.0),
    ("E01", 14400.0),
    ("J01", 7201.0),
    ("C01", 21601.0),
    ("I01", 7201.0),
    ("R01", 1800.0),
];
fn kepler(satellite: Satellite, id: i32, toe: Time, ttr: Time) -> Ephemeris {
    let mut record = plain(1, id, toe, ttr);
    record.satellite = satellite;
    record.group_delay = match satellite.system() {
        System::Galileo => GroupDelay::Galileo {
            e1_e5a: f64::from(id),
            e1_e5b: -f64::from(id),
        },
        System::BeiDou => GroupDelay::BeiDou {
            tgd1: f64::from(id),
            tgd2: -f64::from(id),
        },
        _ => GroupDelay::Tgd(f64::from(id)),
    };
    record
}

fn glonass(satellite: Satellite, id: i32, toe: Time, tof: Time) -> GlonassEphemeris {
    let mut record = glonass_plain(satellite.prn(), id, toe, tof);
    record.svh = id as u32;
    record.channel = id % 7;
    record.dtaun = Some(f64::from(id));
    record
}

fn upload(
    live: &mut LiveNavigation,
    full: &mut Navigation,
    satellite: Satellite,
    id: i32,
    toe: Time,
    sent: Time,
) {
    if satellite.system() == System::Glonass {
        let record = glonass(satellite, id, toe, sent);
        live.insert_glonass(record.clone()).unwrap();
        full.insert_glonass(record);
    } else {
        let record = kepler(satellite, id, toe, sent);
        live.insert(record.clone()).unwrap();
        full.insert(record);
    }
}

fn state_bits(state: Option<SatState>) -> Option<Vec<u64>> {
    state.map(|state| {
        let mut bits = vec![
            state.transmit_time.secs() as u64,
            state.transmit_time.frac().to_bits(),
            u64::from(state.health),
        ];
        bits.extend(
            state
                .position
                .iter()
                .chain(&state.velocity)
                .chain([&state.clock_bias, &state.clock_drift, &state.variance])
                .map(|value| value.to_bits()),
        );
        match state.group_delay {
            GroupDelay::Glonass { dtaun } => {
                bits.push(1);
                bits.extend(dtaun.map(f64::to_bits));
            }
            delay => {
                bits.push(0);
                bits.extend(delay.to_tgd().map(f64::to_bits));
            }
        }
        bits
    })
}

fn same_choices(live: &LiveNavigation, full: &Navigation, satellite: Satellite, time: Time) {
    let view = live.navigation();
    assert_eq!(view.select(satellite, time), full.select(satellite, time));
    assert_eq!(
        view.select_glonass(satellite, time),
        full.select_glonass(satellite, time)
    );
    assert_eq!(
        view.glonass_channel(satellite),
        full.glonass_channel(satellite)
    );
    assert_eq!(
        view.ephemerides()
            .iter()
            .find(|record| record.satellite == satellite),
        full.ephemerides()
            .iter()
            .find(|record| record.satellite == satellite)
    );
    assert_eq!(
        view.glonass_ephemerides()
            .iter()
            .find(|record| record.satellite == satellite),
        full.glonass_ephemerides()
            .iter()
            .find(|record| record.satellite == satellite)
    );
    assert_eq!(
        state_bits(view.satellite_state(satellite, time, 2.0e7)),
        state_bits(full.satellite_state(satellite, time, 2.0e7))
    );
}

#[test]
fn ordered_and_shuffled_uploads_keep_ties_and_sorted_first() {
    let base = week_time(0.0);
    for (name, _) in WINDOWS {
        let satellite = sat_of(name);
        for order in [[0, 1, 2, 3, 4], [4, 1, 3, 0, 2]] {
            let mut live = LiveNavigation::new();
            let mut full = Navigation::new(Vec::new(), None);
            let records = [
                (1, 0.0, 4.0),
                (2, 2.0, 2.0),
                (3, 0.0, 2.0),
                (2, 2.0, 1.0),
                (4, 2.0, 2.0),
            ];
            for i in order {
                let (id, toe, sent) = records[i];
                upload(&mut live, &mut full, satellite, id, base + toe, base + sent);
                for offset in [-1.0, 0.0, 1.0, 2.0, 3.0] {
                    same_choices(&live, &full, satellite, base + offset);
                }
            }
            assert_eq!(live.navigation(), &full);
            assert!(full.index.is_none());
        }
    }
}

