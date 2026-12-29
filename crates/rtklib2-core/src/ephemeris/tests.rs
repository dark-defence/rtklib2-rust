use crate::time::CalendarFields;

use super::str1_data::{
    CASES as STR1_CASES, GLONASS_CASES, GlonassRecord, L77, L101, L117, L133, L137, L149, L569,
    L829, L877, L19493, Record, TraceCase as Str1Case,
};
use super::*;

mod corrected_source;
mod live;
mod precise_source;

fn gps(prn: u8) -> Satellite {
    Satellite::new(System::Gps, prn).unwrap()
}

/// One navigation record of the RINEX 2 file, as the 29 numbers of the record in the order
/// of the file (value 0 to value 28) and the time of clock `toc`. The conversion
/// mirrors the GPS part of the RTKLIB-EX navigation decoder. The file reader is
/// `rinex::read_nav` of `rtklib2-formats`.
struct RinexRecord {
    prn: u8,
    toc: [f64; 6],
    data: [f64; 29],
}

impl RinexRecord {
    fn to_ephemeris(&self) -> Ephemeris {
        let toc = Time::from_calendar(CalendarFields::from_raw(self.toc)).unwrap();
        ephemeris_of(gps(self.prn), toc, &self.data)
    }
}

/// Makes an `Ephemeris` from the values of a navigation record in the order of the
/// file (at least value 0 to value 28; `decode` passes 31 values), as RTKLIB-EX
/// does for the system of the satellite. `toc` is the time of clock of the file. The
/// BeiDou times are BDT in the file and GPS time in the record: `toe` comes from
/// value 11 and `ttr` from value 27, both converted to GPS time. `toe` and `ttr`
/// are then moved to the week of `toc` of the file. The file reader is
/// `rinex::read_nav` of `rtklib2-formats`.
fn ephemeris_of(satellite: Satellite, toc: Time, d: &[f64]) -> Ephemeris {
    let week = d[21] as i32;
    let gps_week_time = |tow: f64| Time::from_gps_week(week, tow).unwrap().adjust_week(toc);
    let mut eph = Ephemeris {
        satellite,
        iode: d[3] as i32,
        iodc: 0,
        sva: 0,
        svh: d[24] as u32,
        week,
        code: 0,
        flag: 0,
        toe: toc,
        toc,
        ttr: toc,
        a: d[10] * d[10],
        e: d[8],
        i0: d[15],
        omg0: d[13],
        omg: d[17],
        m0: d[6],
        deln: d[5],
        omgd: d[18],
        idot: d[19],
        crc: d[16],
        crs: d[4],
        cuc: d[7],
        cus: d[9],
        cic: d[12],
        cis: d[14],
        toes: d[11],
        fit: 0.0,
        f0: d[0],
        f1: d[1],
        f2: d[2],
        group_delay: GroupDelay::Tgd(d[25]),
    };
    match satellite.system() {
        System::Gps | System::Qzss => {
            eph.iodc = d[26] as i32;
            eph.toe = gps_week_time(d[11]);
            eph.ttr = gps_week_time(d[27]);
            eph.code = d[20] as i32;
            eph.sva = ura_index(d[23]);
            eph.flag = d[22] as i32;
            eph.fit = if satellite.system() == System::Gps {
                d[28]
            } else if d[28] == 0.0 {
                2.0
            } else {
                4.0
            };
        }
        System::Galileo => {
            eph.toe = gps_week_time(d[11]);
            eph.ttr = gps_week_time(d[27]);
            eph.code = d[20] as i32;
            eph.sva = sisa_index(d[23]);
            eph.group_delay = GroupDelay::Galileo {
                e1_e5a: d[25],
                e1_e5b: d[26],
            };
        }
        System::BeiDou => {
            let bdt = |tow: f64| {
                Time::from_bdt_week(week, tow)
                    .unwrap()
                    .bdt_to_gps()
                    .adjust_week(toc)
            };
            eph.toc = toc.bdt_to_gps();
            eph.iodc = d[28] as i32;
            eph.toe = bdt(d[11]);
            eph.ttr = bdt(d[27]);
            eph.sva = ura_index(d[23]);
            eph.group_delay = GroupDelay::BeiDou {
                tgd1: d[25],
                tgd2: d[26],
            };
        }
        System::Navic => {
            eph.toe = gps_week_time(d[11]);
            eph.ttr = gps_week_time(d[27]);
            eph.sva = ura_index(d[23]);
        }
        _ => panic!("no record of this system"),
    }
    eph
}

/// A `4 satposs` line of `testdata/reference/spp_gps_0759_trace.txt` and the
/// time `teph` of its `3 satposs` line (field names as in `commands.txt`). The two tags
/// are the literal text that starts these lines in the stored file.
struct TraceCase {
    epoch: [f64; 6],
    prn: u8,
    pr: f64,
    time: f64,
    dt: f64,
    rs: [f64; 3],
    dts: f64,
    var: f64,
}

/// The records that the trace cases need: for each satellite of a case, every
/// record of `testdata/rinex/07590920.05n` with `|toe - teph|` of at most 7201 s
/// at one of the three epochs. The comment above each record names its file lines.
const RECORDS: [RinexRecord; 11] = [
    // File lines 13 to 20.
    RinexRecord {
        prn: 1,
        toc: [2005.0, 4.0, 2.0, 2.0, 0.0, 0.0],
        data: [
            3.966595977540E-04,
            1.705302565820E-12,
            0.000000000000E+00,
            1.400000000000E+02,
            -5.218750000000E+01,
            4.026596389650E-09,
            2.871534990340E+00,
            -2.676621079440E-06,
            5.957618006510E-03,
            4.174187779430E-06,
            5.153636478420E+03,
            5.256000000000E+05,
            1.061707735060E-07,
            -2.493184817740E+00,
            -9.313225746150E-08,
            9.833919144490E-01,
            3.093750000000E+02,
            -1.650496813270E+00,
            -7.889971342930E-09,
            -8.571785642400E-12,
            1.000000000000E+00,
            1.316000000000E+03,
            0.000000000000E+00,
            1.000000000000E+00,
            0.000000000000E+00,
            -3.259629011150E-09,
            3.960000000000E+02,
            5.195760000000E+05,
            0.0,
        ],
    },
    // File lines 21 to 28.
    RinexRecord {
        prn: 3,
        toc: [2005.0, 4.0, 2.0, 0.0, 0.0, 0.0],
        data: [
            9.673088788990E-05,
            3.069544618480E-12,
            0.000000000000E+00,
            8.300000000000E+01,
            1.968750000000E+01,
            5.376652456590E-09,
            2.471116819930E+00,
            1.018866896630E-06,
            6.735791102980E-03,
            7.564201951030E-06,
            5.153730749130E+03,
            5.184000000000E+05,
            -1.005828380580E-07,
            5.354931929380E-01,
            -6.519258022310E-08,
            9.274337998890E-01,
            2.158750000000E+02,
            6.038989687590E-01,
            -8.278916219240E-09,
            -1.525063547670E-10,
            1.000000000000E+00,
            1.316000000000E+03,
            0.000000000000E+00,
            0.000000000000E+00,
            0.000000000000E+00,
            -4.190951585770E-09,
            5.950000000000E+02,
            5.112180000000E+05,
            0.0,
        ],
    },
    // File lines 29 to 36.
    RinexRecord {
        prn: 3,
        toc: [2005.0, 4.0, 2.0, 2.0, 0.0, 0.0],
        data: [
            9.675230830910E-05,
            3.069544618480E-12,
            0.000000000000E+00,
            8.400000000000E+01,
            1.865625000000E+01,
            5.365223376690E-09,
            -2.761934047060E+00,
            9.462237358090E-07,
            6.735803675840E-03,
            7.532536983490E-06,
            5.153730754850E+03,
            5.256000000000E+05,
            -1.490116119380E-08,
            5.354335995070E-01,
            -9.499490261080E-08,
            9.274327714580E-01,
            2.173437500000E+02,
            6.039165179240E-01,
            -8.276773044710E-09,
            -1.303625679630E-10,
            1.000000000000E+00,
            1.316000000000E+03,
            0.000000000000E+00,
            0.000000000000E+00,
            0.000000000000E+00,
            -4.190951585770E-09,
            3.400000000000E+02,
            5.184180000000E+05,
            0.0,
        ],
    },
    // File lines 37 to 44.
    RinexRecord {
        prn: 4,
        toc: [2005.0, 4.0, 2.0, 2.0, 0.0, 0.0],
        data: [
            3.068340010940E-04,
            -2.273736754430E-11,
            0.000000000000E+00,
            1.490000000000E+02,
            8.515625000000E+01,
            4.453756918820E-09,
            5.712637943330E-01,
            4.492700099950E-06,
            7.039358024490E-03,
            8.033588528630E-06,
            5.153595203400E+03,
            5.256000000000E+05,
            1.192092895510E-07,
            1.686277835030E+00,
            3.911554813390E-08,
            9.549858547880E-01,
            2.200625000000E+02,
            3.854291015260E-02,
            -8.025691222710E-09,
            -2.275094834750E-10,
            1.000000000000E+00,
            1.316000000000E+03,
            0.000000000000E+00,
            0.000000000000E+00,
            0.000000000000E+00,
            -6.053596735000E-09,
            1.490000000000E+02,
            5.208780000000E+05,
            0.0,
        ],
    },
    // File lines 77 to 84.
    RinexRecord {
        prn: 11,
        toc: [2005.0, 4.0, 2.0, 0.0, 0.0, 0.0],
        data: [
            2.101357094940E-04,
            3.979039320260E-12,
            0.000000000000E+00,
            2.240000000000E+02,
            7.043750000000E+01,
            5.822385240610E-09,
            1.063119868670E+00,
            3.591179847720E-06,
            4.108081571760E-03,
            7.575377821920E-06,
            5.153675613400E+03,
            5.184000000000E+05,
            4.470348358150E-08,
            1.543293829710E+00,
            1.303851604460E-08,
            9.022531351960E-01,
            2.021875000000E+02,
            2.362906364190E-01,
            -8.617144331420E-09,
            -3.150131266950E-10,
            1.000000000000E+00,
            1.316000000000E+03,
            0.000000000000E+00,
            0.000000000000E+00,
            0.000000000000E+00,
            -1.210719347000E-08,
            4.800000000000E+02,
            5.112180000000E+05,
            0.0,
        ],
    },
    // File lines 85 to 92.
    RinexRecord {
        prn: 11,
        toc: [2005.0, 4.0, 2.0, 2.0, 0.0, 0.0],
        data: [
            2.101645804940E-04,
            3.979039320260E-12,
            0.000000000000E+00,
            2.250000000000E+02,
            6.296875000000E+01,
            5.762025523380E-09,
            2.113136624420E+00,
            3.255903720860E-06,
            4.107686574570E-03,
            7.590278983120E-06,
            5.153676961900E+03,
            5.256000000000E+05,
            -3.352761268620E-08,
            1.543231477210E+00,
            5.774199962620E-08,
            9.022511544050E-01,
            2.005625000000E+02,
            2.364631203120E-01,
            -8.586786393040E-09,
            -2.471531590500E-10,
            1.000000000000E+00,
            1.316000000000E+03,
            0.000000000000E+00,
            0.000000000000E+00,
            0.000000000000E+00,
            -1.210719347000E-08,
            4.810000000000E+02,
            5.184180000000E+05,
            0.0,
        ],
    },
    // File lines 125 to 132.
    RinexRecord {
        prn: 20,
        toc: [2005.0, 4.0, 1.0, 23.0, 59.0, 44.0],
        data: [
            -7.536308839920E-05,
            2.273736754430E-12,
            0.000000000000E+00,
            7.300000000000E+01,
            6.643750000000E+01,
            4.570547496030E-09,
            -1.360403297570E+00,
            3.520399332050E-06,
            2.565596834760E-03,
            3.626570105550E-06,
            5.153752218250E+03,
            5.183840000000E+05,
            3.911554813390E-08,
            2.705221236470E+00,
            5.587935447690E-09,
            9.619379867500E-01,
            3.139375000000E+02,
            1.398322896370E+00,
            -8.266415996160E-09,
            6.785996764510E-11,
            1.000000000000E+00,
            1.316000000000E+03,
            0.000000000000E+00,
            0.000000000000E+00,
            0.000000000000E+00,
            -6.984919309620E-09,
            7.300000000000E+01,
            5.132580000000E+05,
            0.0,
        ],
    },
    // File lines 133 to 140.
    RinexRecord {
        prn: 20,
        toc: [2005.0, 4.0, 2.0, 2.0, 0.0, 0.0],
        data: [
            -7.534679025410E-05,
            2.273736754430E-12,
            0.000000000000E+00,
            7.400000000000E+01,
            5.706250000000E+01,
            4.576262035980E-09,
            -3.085393151690E-01,
            2.902001142500E-06,
            2.564652008000E-03,
            4.146248102190E-06,
            5.153748853680E+03,
            5.256000000000E+05,
            1.676380634310E-08,
            2.705161779090E+00,
            3.911554813390E-08,
            9.619385207150E-01,
            3.038125000000E+02,
            1.398927295120E+00,
            -8.240343518650E-09,
            5.000208233570E-11,
            1.000000000000E+00,
            1.316000000000E+03,
            0.000000000000E+00,
            0.000000000000E+00,
            0.000000000000E+00,
            -6.984919309620E-09,
            7.400000000000E+01,
            5.184180000000E+05,
            0.0,
        ],
    },
    // File lines 149 to 156.
    RinexRecord {
        prn: 23,
        toc: [2005.0, 4.0, 2.0, 2.0, 0.0, 0.0],
        data: [
            2.059829421340E-04,
            -2.046363078990E-12,
            0.000000000000E+00,
            2.170000000000E+02,
            -5.781250000000E+01,
            4.597334513080E-09,
            -2.243261010750E+00,
            -2.888962626460E-06,
            3.750981763010E-03,
            4.192814230920E-06,
            5.153699323650E+03,
            5.256000000000E+05,
            -5.215406417850E-08,
            -2.526289084160E+00,
            4.470348358150E-08,
            9.641021429070E-01,
            3.020000000000E+02,
            2.231894652220E+00,
            -8.177840626900E-09,
            2.321525263690E-11,
            1.000000000000E+00,
            1.316000000000E+03,
            0.000000000000E+00,
            2.000000000000E+00,
            0.000000000000E+00,
            -2.142041921620E-08,
            4.730000000000E+02,
            5.215680000000E+05,
            0.0,
        ],
    },
    // File lines 181 to 188.
    RinexRecord {
        prn: 28,
        toc: [2005.0, 4.0, 2.0, 0.0, 0.0, 0.0],
        data: [
            4.686601459980E-05,
            -1.136868377220E-13,
            0.000000000000E+00,
            1.110000000000E+02,
            -2.118750000000E+01,
            4.513045048780E-09,
            -1.942447522480E+00,
            -1.190230250360E-06,
            9.983274503610E-03,
            8.240342140200E-06,
            5.153637123110E+03,
            5.184000000000E+05,
            1.061707735060E-07,
            -4.156684433110E-01,
            -1.341104507450E-07,
            9.596524230210E-01,
            2.193125000000E+02,
            -2.336744732470E+00,
            -7.693177650480E-09,
            3.071556620160E-10,
            1.000000000000E+00,
            1.316000000000E+03,
            0.000000000000E+00,
            0.000000000000E+00,
            0.000000000000E+00,
            -1.024454832080E-08,
            1.110000000000E+02,
            5.117520000000E+05,
            0.0,
        ],
    },
    // File lines 189 to 196.
    RinexRecord {
        prn: 28,
        toc: [2005.0, 4.0, 2.0, 2.0, 0.0, 0.0],
        data: [
            4.686508327720E-05,
            -1.136868377220E-13,
            0.000000000000E+00,
            1.120000000000E+02,
            -1.531250000000E+01,
            4.687338073240E-09,
            -8.923215057780E-01,
            -7.990747690200E-07,
            9.983312920670E-03,
            8.249655365940E-06,
            5.153635662080E+03,
            5.256000000000E+05,
            1.639127731320E-07,
            -4.157236070250E-01,
            2.272427082060E-07,
            9.596528838400E-01,
            2.199062500000E+02,
            -2.336667025180E+00,
            -7.999975792930E-09,
            1.442917313410E-10,
            1.000000000000E+00,
            1.316000000000E+03,
            0.000000000000E+00,
            0.000000000000E+00,
            0.000000000000E+00,
            -1.024454832080E-08,
            1.120000000000E+02,
            5.184180000000E+05,
            0.0,
        ],
    },
];

/// The trace lines that are checked. Source of every number: the named line of
/// `testdata/reference/spp_gps_0759_trace.txt` (the output of the C program built
/// from the reference commit). Three epochs: the first (line 3), one
/// in the middle (line 537) and the last (line 1065). `epoch` is the `teph` of
/// the block, `pr` and the other fields are the ones of the `4 satposs` line.
const CASES: [TraceCase; 8] = [
    // Trace line 4 (epoch line 3).
    TraceCase {
        epoch: [2005.0, 4.0, 2.0, 0.0, 0.0, 0.0],
        prn: 3,
        pr: 24767686.375,
        time: 0.917287160,
        dt: 0.000096731,
        rs: [-24595184.341, -10320589.582, 1244218.674],
        dts: 96721.355,
        var: 5.760,
    },
    // Trace line 9 (epoch line 3).
    TraceCase {
        epoch: [2005.0, 4.0, 2.0, 0.0, 0.0, 0.0],
        prn: 20,
        pr: 21565852.190,
        time: 0.928139423,
        dt: -0.000075363,
        rs: [-23036169.086, 13172079.739, 766984.165],
        dts: -75357.307,
        var: 5.760,
    },
    // Trace line 11 (epoch line 3).
    TraceCase {
        epoch: [2005.0, 4.0, 2.0, 0.0, 0.0, 0.0],
        prn: 28,
        pr: 21543408.487,
        time: 0.928092058,
        dt: 0.000046866,
        rs: [-2383676.578, 17483698.398, 19982740.575],
        dts: 46887.234,
        var: 5.760,
    },
    // Trace line 538 (epoch line 537).
    TraceCase {
        epoch: [2005.0, 4.0, 2.0, 0.0, 30.0, 0.002],
        prn: 1,
        pr: 25666732.384,
        time: 0.915988346,
        dt: 0.000396650,
        rs: [-19477010.055, -15480401.059, 9519102.838],
        dts: 396638.539,
        var: 5.760,
    },
    // Trace line 541 (epoch line 537).
    TraceCase {
        epoch: [2005.0, 4.0, 2.0, 0.0, 30.0, 0.002],
        prn: 11,
        pr: 21524578.490,
        time: 0.929991592,
        dt: 0.000210143,
        rs: [-15879805.526, 4282077.752, 20821976.203],
        dts: 210133.737,
        var: 5.760,
    },
    // Trace line 1066 (epoch line 1065).
    TraceCase {
        epoch: [2005.0, 4.0, 2.0, 0.0, 59.0, 30.005],
        prn: 1,
        pr: 26071359.422,
        time: 0.917638652,
        dt: 0.000396653,
        rs: [-16899246.412, -14872020.083, 14302698.620],
        dts: 396643.667,
        var: 5.760,
    },
    // Trace line 1067 (epoch line 1065).
    TraceCase {
        epoch: [2005.0, 4.0, 2.0, 0.0, 59.0, 30.005],
        prn: 4,
        pr: 25633015.846,
        time: 0.919190546,
        dt: 0.000306917,
        rs: [5259693.494, 25784541.541, 1739824.853],
        dts: 306915.862,
        var: 5.760,
    },
    // Trace line 1072 (epoch line 1065).
    TraceCase {
        epoch: [2005.0, 4.0, 2.0, 0.0, 59.0, 30.005],
        prn: 23,
        pr: 26444999.610,
        time: 0.916582986,
        dt: 0.000205990,
        rs: [-24051317.710, 1927758.774, -11324401.107],
        dts: 205993.456,
        var: 5.760,
    },
];

fn trace_navigation() -> Navigation {
    let records = RECORDS.iter().map(RinexRecord::to_ephemeris).collect();
    Navigation::new(records, None)
}

/// Checks `got` against `want` with the bound, and keeps the largest difference.
fn check(worst: &mut f64, what: &str, got: f64, want: f64, bound: f64) {
    let diff = (got - want).abs();
    assert!(
        diff <= bound,
        "{what}: got {got}, want {want}, difference {diff} above {bound}"
    );
    *worst = worst.max(diff);
}

/// Expected values: the trace lines of `CASES`. The ephemeris records are the
/// literals of `RECORDS` (lines of `07590920.05n`). The record for each
/// satellite is chosen by `Navigation::select` from all candidates; for every
/// case the record list holds a second candidate 7200 s away (or, for G01, G04
/// and G23, no earlier one), so a wrong choice gives another position. The
/// bounds are half a unit of the printed digit plus a slack.
#[test]
fn satellite_state_matches_the_c_trace() {
    let nav = trace_navigation();
    // dt, time, x, y, z, dts, var
    let mut worst = [0.0_f64; 7];
    for c in &CASES {
        let epoch = Time::from_calendar(CalendarFields::from_raw(c.epoch)).unwrap();
        let sat = gps(c.prn);
        let eph = nav.select(sat, epoch).unwrap();
        let dt = eph.clock_bias(epoch + (-c.pr / CLIGHT));
        let state = nav.satellite_state(sat, epoch, c.pr).unwrap();
        let what = |name: &str| format!("G{:02} {name}", c.prn);
        check(&mut worst[0], &what("dt"), dt, c.dt, 5e-10 + 1e-15);
        check(
            &mut worst[1],
            &what("time"),
            state.transmit_time.frac(),
            c.time,
            5e-10 + 1e-12,
        );
        for (axis, (got, want)) in state
            .position
            .as_array()
            .iter()
            .zip(c.rs.iter())
            .enumerate()
        {
            check(
                &mut worst[2 + axis],
                &what("rs"),
                *got,
                *want,
                0.0005 + 1e-6,
            );
        }
        check(
            &mut worst[5],
            &what("dts"),
            state.clock_bias * 1e9,
            c.dts,
            0.0005 + 1e-6,
        );
        check(
            &mut worst[6],
            &what("var"),
            state.variance,
            c.var,
            0.0005 + 1e-9,
        );
        assert_eq!(state.health, 0);
        assert_eq!(state.group_delay, eph.group_delay);
    }
    println!("largest differences dt, time, x, y, z, dts, var: {worst:?}");
}

fn week_time(tow: f64) -> Time {
    Time::from_gps_week(1316, tow).unwrap()
}

/// A GPS record with plain values, for the tests of rules. `id` is stored in `iode`.
fn plain(prn: u8, id: i32, toe: Time, ttr: Time) -> Ephemeris {
    Ephemeris {
        satellite: gps(prn),
        iode: id,
        iodc: 0,
        sva: 0,
        svh: 0,
        week: 1316,
        code: 0,
        flag: 0,
        toe,
        toc: toe,
        ttr,
        a: 26_560_000.0,
        e: 0.01,
        i0: 0.9,
        omg0: 0.5,
        omg: 0.6,
        m0: 1.0,
        deln: 0.0,
        omgd: 0.0,
        idot: 0.0,
        crc: 0.0,
        crs: 0.0,
        cuc: 0.0,
        cus: 0.0,
        cic: 0.0,
        cis: 0.0,
        toes: 0.0,
        fit: 0.0,
        f0: 0.0,
        f1: 0.0,
        f2: 0.0,
        group_delay: GroupDelay::Tgd(0.0),
    }
}

fn ids(nav: &Navigation) -> Vec<i32> {
    nav.ephemerides().iter().map(|e| e.iode).collect()
}

/// Source: RTKLIB-EX source, read: the first index whose value is not below the URA,
/// 15 when none.
#[test]
fn ura_index_follows_the_table() {
    let cases = [
        (2.0, 0),
        (2.4, 0),
        (2.5, 1),
        (3.4, 1),
        (6144.0, 14),
        (6145.0, 15),
        (f64::NAN, 15),
        (0.0, 0),
        (-1.0, 0),
        (f64::INFINITY, 15),
    ];
    for (ura, index) in cases {
        assert_eq!(ura_index(ura), index, "{ura}");
    }
}

/// Source: RTKLIB-EX source, read: the GPS table value squared for 0 to 14 and `6144^2`
/// otherwise (the C argument is an `int`; a `u8` cannot be negative).
#[test]
fn ura_variance_follows_the_table() {
    assert_eq!(ura_variance(0), 2.4 * 2.4);
    assert_eq!(ura_variance(14), 6144.0 * 6144.0);
    assert_eq!(ura_variance(15), 6144.0 * 6144.0);
    assert_eq!(ura_variance(u8::MAX), 6144.0 * 6144.0);
}

/// Source: RTKLIB-EX source, read: sort by `ttr`, `toe`, satellite.
#[test]
fn new_sorts_by_ttr_toe_and_satellite() {
    let nav = Navigation::new(
        vec![
            plain(5, 1, week_time(100.0), week_time(300.0)),
            plain(5, 2, week_time(900.0), week_time(100.0)),
            plain(7, 3, week_time(500.0), week_time(100.0)),
            plain(2, 4, week_time(500.0), week_time(100.0)),
            plain(3, 5, week_time(500.0), week_time(100.0)),
        ],
        None,
    );
    // same ttr: toe 500 before 900; same ttr and toe: satellite 2, 3, 7.
    assert_eq!(ids(&nav), vec![4, 5, 3, 2, 1]);
}

/// Source: RTKLIB-EX source, read: the sort compares whole seconds only. The fractions
/// of `ttr` are ignored: record 1 has the larger `toe` and the smaller fraction, and
/// still comes second.
#[test]
fn new_sorts_by_whole_seconds_only() {
    let nav = Navigation::new(
        vec![
            plain(5, 1, week_time(200.0), week_time(100.1)),
            plain(5, 2, week_time(100.0), week_time(100.9)),
        ],
        None,
    );
    assert_eq!(ids(&nav), vec![2, 1]);
}

/// Known difference D11, source: RTKLIB-EX source, read: C removes a record when it
/// equals satellite, whole seconds of `toe` and `iode` of the record that it kept
/// before it. This code removes a record when any held record has the same key, so the
/// third and fourth record below (the same key as the first) both go; C keeps the
/// third one, because the kept record before it is the second one. Expected values
/// follow the rule of rtklib2 for known difference D11 (see the documentation of
/// `Navigation::new`).
#[test]
fn new_removes_the_later_record_of_a_key() {
    let toe = week_time(1000.0);
    let other_toe = plain(5, 5, week_time(2000.0), week_time(50.0));
    let mut same_second = plain(5, 6, week_time(2000.5), week_time(60.0));
    same_second.iode = 5;
    let nav = Navigation::new(
        vec![
            plain(5, 5, toe, week_time(10.0)), // kept
            plain(5, 6, toe, week_time(20.0)), // other iode: kept
            plain(5, 5, toe, week_time(30.0)), // key of the first: removed (C keeps it, D11)
            plain(5, 5, toe, week_time(40.0)), // key of the first: removed
            other_toe,                         // other toe: kept
            same_second,                       // same toe second and iode: removed
        ],
        None,
    );
    let ttrs: Vec<i64> = nav.ephemerides().iter().map(|e| e.ttr.secs()).collect();
    let base = week_time(0.0).secs();
    assert_eq!(ttrs, vec![base + 10, base + 20, base + 50]);
}

/// Source: RTKLIB-EX source, read: candidates have `|toe - time|` of at most 7201 s
/// (the GPS limit of 7200 s plus 1 s).
#[test]
fn select_limit_is_7201_seconds() {
    let time = week_time(100_000.0);
    for (offset, found) in [
        (-7201.0, true),
        (7201.0, true),
        (-7201.5, false),
        (7201.5, false),
    ] {
        let toe = time + offset;
        let nav = Navigation::new(vec![plain(5, 1, toe, toe)], None);
        assert_eq!(nav.select(gps(5), time).is_some(), found, "{offset}");
    }
}

/// Source: RTKLIB-EX source, read: the smallest `|toe - time|` wins.
/// Records of other satellites are ignored (G06 has a record that is nearer).
#[test]
fn select_picks_the_nearest_toe() {
    let time = week_time(100_000.0);
    let rec = |prn, id, offset: f64| plain(prn, id, time + offset, time + offset);
    let nav = Navigation::new(
        vec![
            rec(5, 1, -300.0),
            rec(5, 2, 200.0),
            rec(5, 3, -5000.0),
            rec(6, 4, 1.0),
        ],
        None,
    );
    assert_eq!(nav.select(gps(5), time).unwrap().iode, 2);
    assert_eq!(nav.select(gps(6), time).unwrap().iode, 4);
    assert!(nav.select(gps(7), time).is_none());
}

/// Source: RTKLIB-EX source, read: on a tie the later record of the sorted list wins. Both
/// orders are tested.
#[test]
fn select_on_a_tie_picks_the_later_record() {
    let time = week_time(100_000.0);
    for (ttr_before, ttr_after, expected) in [(10.0, 20.0, 2), (20.0, 10.0, 1)] {
        let nav = Navigation::new(
            vec![
                plain(5, 1, time + (-100.0), week_time(ttr_before)),
                plain(5, 2, time + 100.0, week_time(ttr_after)),
            ],
            None,
        );
        // sorted by ttr, so the record with the larger ttr is the later one
        assert_eq!(nav.select(gps(5), time).unwrap().iode, expected);
    }
}

/// Selection with real records where the nearest record is not the first record of the
/// satellite in the file: G03 of `07590920.05n` has `toe` 518400 (file lines 21 to 28)
/// and 525600 (lines 29 to 36). At tow 523800 the distances are 5400 s and 1800 s, so
/// the second record wins. Source: RTKLIB-EX source, read: the record with the
/// smallest `|toe - time|` wins; the expected value is worked out by hand; the stored
/// trace ends at 00:59:30 and has no such case.
#[test]
fn select_picks_a_later_record_of_the_file() {
    let nav = trace_navigation();
    let eph = nav.select(gps(3), week_time(523_800.0)).unwrap();
    assert_eq!(eph.toe.to_gps_week().1, 525_600.0);
    let eph = nav.select(gps(3), week_time(520_000.0)).unwrap();
    assert_eq!(eph.toe.to_gps_week().1, 518_400.0);
}

/// Known difference K9, source: RTKLIB-EX source, read: C casts the difference of the
/// whole seconds of `ttr` to `int`. Record B has `ttr` 4000 weeks after the `ttr` of
/// record A: the difference is 4000 * 604800 = 2_419_200_000 s. C casts it to `int`
/// and gets 2_419_200_000 - 2^32 = -1_875_767_296, so C sorts B before A. This code
/// compares exactly and sorts A before B. Records C and D have the same `ttr`, `toe`
/// and satellite and another `iode`; C may swap them in its sort (not stable), this
/// code keeps the input order (D, then C). Expected values follow the rule of rtklib2
/// for known difference K9 (see the documentation of `Navigation::new`).
#[test]
fn k9_sort_is_stable_and_exact() {
    let toe = week_time(100.0);
    let far = Time::from_gps_week(1316 + 4000, 0.0).unwrap();
    let a = plain(5, 1, toe, week_time(0.0));
    let b = plain(5, 2, toe, far);
    assert!(far - week_time(0.0) > f64::from(i32::MAX));
    let nav = Navigation::new(vec![b, a], None);
    assert_eq!(ids(&nav), vec![1, 2]);

    let c = plain(6, 3, toe, week_time(50.0));
    let d = plain(6, 4, toe, week_time(50.0));
    let nav = Navigation::new(vec![d, c], None);
    assert_eq!(ids(&nav), vec![4, 3]);
}

/// Source: RTKLIB-EX source, read, worked out by hand. The record has toc = T,
/// toe = T + 100 s, e = 0, f0 = 0, f1 = 0.5, f2 = 0.
///
/// `clock_bias(T + 10)`: ts = 10 (from `toc`). Round 1: t = 10 - 0.5 * 10 = 5.
/// Round 2: t = 10 - 0.5 * 5 = 7.5. Result 0.5 * 7.5 = 3.75. One round would give
/// 0.5 * 5 = 2.5. With `toe` in place of `toc`: ts = -90, t = -45, then -67.5,
/// result -33.75.
///
/// `position(T + 10)`: tk = 10 from `toc`, clock 0.5 * 10 = 5.0; the relativity
/// term has the factor e = 0, so it is 0. With `toe` in place of `toc`: -45.
/// All values are exact in binary floating point.
#[test]
fn clock_uses_toc_and_two_iterations() {
    let t = week_time(100_000.0);
    let mut eph = plain(5, 1, t + 100.0, t);
    eph.toc = t;
    eph.e = 0.0;
    eph.f1 = 0.5;
    assert_eq!(eph.clock_bias(t + 10.0), 3.75);
    assert_eq!(eph.position(t + 10.0).unwrap().clock_bias, 5.0);
}

/// Source: RTKLIB-EX source, read. GLONASS and SBAS have no Kepler orbit: the functions
/// give `None` (RTKLIB-EX keeps their records in other lists).
#[test]
fn systems_without_a_kepler_orbit_give_none() {
    let time = week_time(100_000.0);
    for (system, prn) in [(System::Glonass, 5), (System::Sbas, 120)] {
        let satellite = Satellite::new(system, prn).unwrap();
        let mut eph = plain(5, 1, time, time);
        eph.satellite = satellite;
        let nav = Navigation::new(vec![eph.clone()], None);
        assert!(nav.select(satellite, time).is_none(), "{satellite}");
        assert!(nav.satellite_state(satellite, time, 2.0e7).is_none());
        assert!(eph.position(time).is_none());
    }
}

/// Source: RTKLIB-EX source, read: `a <= 0.0` stops the function. Expected values follow
/// the rule of rtklib2: `None` (for `satellite_state` known difference K2, see the
/// documentation of `Navigation::satellite_state`).
#[test]
fn position_is_none_for_a_not_above_zero() {
    let time = week_time(100_000.0);
    for a in [0.0, -1.0, -0.0] {
        let mut eph = plain(5, 1, time, time);
        eph.a = a;
        assert!(eph.position(time).is_none(), "{a}");
        let nav = Navigation::new(vec![eph], None);
        assert!(nav.satellite_state(gps(5), time, 2.0e7).is_none(), "{a}");
    }
    assert!(plain(5, 1, time, time).position(time).is_some());
}

/// Bad input: no panic, no endless loop. NaN, infinity, a huge `iode`, an index
/// above the URA table, an empty list and a time far away.
#[test]
fn bad_input_does_not_panic() {
    let time = week_time(100_000.0);
    let empty = Navigation::new(Vec::new(), None);
    assert!(empty.ephemerides().is_empty());
    assert!(empty.select(gps(5), time).is_none());
    assert!(empty.satellite_state(gps(5), time, 2.0e7).is_none());

    let mut eph = plain(5, i32::MAX, time, time);
    eph.sva = u8::MAX;
    let nav = Navigation::new(vec![eph.clone(), eph.clone()], None);
    assert_eq!(nav.ephemerides().len(), 1);
    assert_eq!(
        nav.satellite_state(gps(5), time, 2.0e7).unwrap().variance,
        6144.0 * 6144.0
    );

    // NaN pseudorange and NaN time: a state with NaN values, or None.
    let state = nav.satellite_state(gps(5), time, f64::NAN).unwrap();
    assert!(state.position.as_array().iter().all(|x| x.is_nan()));
    assert!(nav.select(gps(5), time + f64::NAN).is_none());
    let state = nav.satellite_state(gps(5), time, f64::INFINITY).unwrap();
    assert!(!state.clock_bias.is_finite());

    // NaN and infinite fields.
    for broken in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut e = eph.clone();
        e.e = broken;
        e.m0 = broken;
        e.f0 = broken;
        let _ = e.position(time);
        let _ = e.clock_bias(time);
        e.a = broken;
        let _ = e.position(time);
    }
    let mut nan_toe = eph.clone();
    nan_toe.toe = time + f64::NAN;
    let nav = Navigation::new(vec![nan_toe], None);
    assert!(nav.select(gps(5), time).is_none());

    // The Kepler iteration does not converge for e close to 1 and a large M:
    // RTKLIB-EX stops after 30 steps and goes on; so does the code.
    let mut e = eph.clone();
    e.e = 0.999_999_999_9;
    e.m0 = 1.0e6;
    assert!(e.position(time + 1.0e7).is_some());
    // A time far from `toe`.
    assert!(eph.position(time + 1.0e15).is_some());
}

// ---- Tests for Galileo, BeiDou, QZSS and NavIC ----

/// Satellite from its id text, for example `E13`.
fn sat_of(id: &str) -> Satellite {
    id.parse().unwrap()
}

fn with_satellite(mut eph: Ephemeris, id: &str) -> Ephemeris {
    eph.satellite = sat_of(id);
    eph
}

/// A number of a RINEX 3 navigation line: the text between two columns, blank is 0.0
/// (RTKLIB-EX also gives 0.0 for a blank field).
fn field(line: &str, from: usize, to: usize) -> f64 {
    let end = to.min(line.len());
    if from >= end {
        return 0.0;
    }
    let text = line[from..end].trim();
    if text.is_empty() {
        0.0
    } else {
        text.parse().unwrap()
    }
}

/// The satellite, the time of clock (the calendar time of the first line as it stands in
/// the file) and the values 0 to 30 of the lines of a RINEX 3 record, in the order of the
/// file: three values in the first line after the time, then four in each following line.
fn record_values(lines: &[&str]) -> (Satellite, Time, Vec<f64>) {
    let first = lines[0];
    let satellite = sat_of(&first[0..3]);
    let toc_fields: Vec<f64> = first[4..23]
        .split_whitespace()
        .map(|x| x.parse().unwrap())
        .collect();
    let toc_calendar: [f64; 6] = toc_fields.try_into().unwrap();
    let mut data: Vec<f64> = (0..3)
        .map(|k| field(first, 23 + 19 * k, 42 + 19 * k))
        .collect();
    for line in &lines[1..] {
        data.extend((0..4).map(|k| field(line, 4 + 19 * k, 23 + 19 * k)));
    }
    (
        satellite,
        Time::from_calendar(CalendarFields::from_raw(toc_calendar)).unwrap(),
        data,
    )
}

/// Makes an `Ephemeris` from the 8 lines of a RINEX 3 record: it reads the satellite,
/// the time of clock and the values 0 to 30 in the order of the file
/// and calls [`ephemeris_of`].
fn decode(record: &Record) -> Ephemeris {
    let (satellite, toc, data) = record_values(&record.lines);
    ephemeris_of(satellite, toc, &data)
}

fn navigation_of(records: &[&Record]) -> Navigation {
    Navigation::new(records.iter().map(|r| decode(r)).collect(), None)
}

/// Bounds of the trace tests (start values): one axis (m), the clock bias (ns),
/// the variance (m^2).
const POSITION_BOUND: f64 = 1e-3;
const CLOCK_BOUND: f64 = 1e-3;
const VARIANCE_BOUND: f64 = 1e-3;

/// Differences of one case of the trace to the state of `nav`: the largest
/// position difference of one axis, and the differences of `dts` and `var`.
fn case_differences(case: &Str1Case, nav: &Navigation) -> (f64, f64, f64) {
    let epoch = Time::from_calendar(CalendarFields::from_raw(case.epoch)).unwrap();
    let state = nav
        .satellite_state(sat_of(case.satellite), epoch, case.pr)
        .unwrap();
    (
        axis_difference(state.position.as_array(), &case.rs),
        (state.clock_bias * 1e9 - case.dts).abs(),
        (state.variance - case.var).abs(),
    )
}

/// Expected values: the lines `4 satposs` of
/// `testdata/reference/spp_multi_str1_trace.txt` named in `str1_data.rs`, made by
/// the C program. The records are copied from the navigation file. Cases: Galileo
/// (E13, E23, E16, E14), BeiDou GEO (C01 twice), BeiDou non-GEO (C07 IGSO, C19
/// MEO) and QZSS (J02, J04, J09). Each case also holds the next nearest toe, so a
/// wrong choice of the record gives another result.
#[test]
fn satellite_state_matches_the_c_trace_for_the_new_systems() {
    for case in &STR1_CASES {
        let nav = navigation_of(case.records);
        let epoch = Time::from_calendar(CalendarFields::from_raw(case.epoch)).unwrap();
        let sat = sat_of(case.satellite);
        let eph = nav.select(sat, epoch).unwrap();
        let dt = eph.clock_bias(epoch + (-case.pr / CLIGHT));
        let state = nav.satellite_state(sat, epoch, case.pr).unwrap();
        let (position, clock, variance) = case_differences(case, &nav);
        println!(
            "{} trace line {}: position {position:e} m, dts {clock:e} ns, var {variance:e}",
            case.satellite, case.trace_line
        );
        let what = |name: &str| format!("{} line {} {name}", case.satellite, case.trace_line);
        assert!(position <= POSITION_BOUND, "{}", what("rs"));
        assert!(clock <= CLOCK_BOUND, "{}", what("dts"));
        assert!(variance <= VARIANCE_BOUND, "{}", what("var"));
        // the printed digits of `dt` and `time` are 9 decimals
        assert!((dt - case.dt).abs() <= 5e-10 + 1e-15, "{}", what("dt"));
        assert!(
            (state.transmit_time.frac() - case.time).abs() <= 5e-10 + 1e-12,
            "{}",
            what("time")
        );
    }
}

/// The satellites E13, E23 and E14 have an I/NAV record and an F/NAV record at the toe
/// that C chose (the trace shows the F/NAV clock: the later `ttr` wins the tie of the
/// selection). With both records the state is the one of the trace; with the I/NAV
/// records alone the clock differs by more than the bound (the two records have
/// another `af0`).
#[test]
fn galileo_inav_and_fnav_records_follow_the_c_choice() {
    for id in ["E13", "E23", "E14"] {
        let case = STR1_CASES.iter().find(|c| c.satellite == id).unwrap();
        let both = navigation_of(case.records);
        let (position, clock, variance) = case_differences(case, &both);
        assert!(position <= POSITION_BOUND && clock <= CLOCK_BOUND, "{id}");
        assert!(variance <= VARIANCE_BOUND, "{id}");
        let inav: Vec<&Record> = case
            .records
            .iter()
            .copied()
            .filter(|r| decode(r).code & GALILEO_FNAV_BITS == 0)
            .collect();
        assert!(inav.len() < case.records.len(), "{id} has F/NAV records");
        let (_, clock, _) = case_differences(case, &navigation_of(&inav));
        println!("{id}: I/NAV alone gives a clock difference of {clock} ns");
        assert!(clock > CLOCK_BOUND, "{id}: {clock}");
    }
}

/// C01 is a BeiDou GEO satellite (PRN 5 or less): the trace matches the GEO branch.
/// The same record under the satellite C06 (a satellite that is not GEO) uses the
/// other branch and is far from the trace (more than 1 m). The record of the IGSO
/// satellite C07 under C05 (GEO) is far from its trace too, and under C06 it gives the
/// same position (the PRN 6 limit).
#[test]
fn beidou_geo_branch_is_used_for_geo_satellites_only() {
    let far = |got: &[f64; 3], want: &[f64; 3]| {
        got.iter()
            .zip(want)
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f64>()
            .sqrt()
    };
    let case_of = |id: &str| STR1_CASES.iter().find(|c| c.satellite == id).unwrap();
    for (id, as_id, same) in [
        ("C01", "C01", true),
        ("C01", "C06", false),
        ("C07", "C07", true),
        ("C07", "C06", true),
        ("C07", "C05", false),
    ] {
        let case = case_of(id);
        let nav = navigation_of(case.records);
        let epoch = Time::from_calendar(CalendarFields::from_raw(case.epoch)).unwrap();
        let state = nav.satellite_state(sat_of(id), epoch, case.pr).unwrap();
        let eph = nav.select(sat_of(id), epoch).unwrap().clone();
        let other = with_satellite(eph, as_id);
        let position = other.position(state.transmit_time).unwrap().position;
        let distance = far(position.as_array(), &case.rs);
        println!("{id} record as {as_id}: {distance} m from the trace");
        if same {
            assert!(distance <= 1e-3, "{id} as {as_id}: {distance}");
        } else {
            assert!(distance > 1.0, "{id} as {as_id}: {distance}");
        }
    }
}

/// Source: RTKLIB-EX source, read: NavIC and QZSS use the GPS constants; Galileo and
/// BeiDou use their own. The same record under the five satellites, 7200 s after
/// `toe`: GPS, QZSS and NavIC give the same position; Galileo and BeiDou differ by
/// more than 0.1 m from it.
#[test]
fn navic_and_qzss_use_the_gps_constants() {
    let toe = week_time(100_000.0);
    let now = toe + 7200.0;
    let base = plain(5, 1, toe, toe);
    let position = |id: &str| {
        with_satellite(base.clone(), id)
            .position(now)
            .unwrap()
            .position
    };
    let gps_position = position("G05");
    assert_eq!(position("I05"), gps_position);
    assert_eq!(position("J01"), gps_position);
    for id in ["E05", "C06"] {
        let other = position(id);
        let distance = other
            .as_array()
            .iter()
            .zip(gps_position.as_array())
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f64>()
            .sqrt();
        println!("{id} is {distance} m from the GPS position");
        assert!(distance > 0.1, "{id}: {distance}");
    }
}

/// Source: RTKLIB-EX source, read: the variance of Galileo uses the
/// SISA table and the other systems the URA table. The index 49 is 0.49 m for
/// Galileo and 6144 m (above the URA table) for the other systems.
#[test]
fn variance_table_depends_on_the_system() {
    let toe = week_time(100_000.0);
    let mut galileo = with_satellite(plain(5, 1, toe, toe), "E05");
    galileo.sva = 49;
    let mut navic = with_satellite(galileo.clone(), "I05");
    navic.sva = 49;
    assert!((galileo.position(toe).unwrap().variance - 0.49 * 0.49).abs() < 1e-12);
    assert_eq!(navic.position(toe).unwrap().variance, 6144.0 * 6144.0);
    for id in ["C06", "J01", "G05"] {
        let mut eph = with_satellite(galileo.clone(), id);
        eph.sva = 2;
        assert_eq!(eph.position(toe).unwrap().variance, 4.85 * 4.85, "{id}");
    }
}

/// Source: RTKLIB-EX source, read (the SISA index rule). Every edge of
/// the four ranges: the value of the edge and the next value. A NaN gives 255, the rule of
/// rtklib2 (known difference K16 of the documentation of
/// `rtklib2_core::ephemeris::sisa_index`: RTKLIB-EX casts the rounded NaN to `int`).
#[test]
fn sisa_index_follows_the_c_ranges() {
    let cases = [
        (0.0, 0),
        (0.01, 1),
        (0.49, 49),
        (0.50, 50),
        (0.52, 51),
        (0.98, 74),
        (1.00, 75),
        (1.04, 76),
        (1.96, 99),
        (2.00, 100),
        (2.16, 101),
        (6.00, 125),
        (6.01, 255),
        (-0.01, 255),
        (f64::NAN, 255),
        (f64::INFINITY, 255),
        (f64::NEG_INFINITY, 255),
    ];
    for (value, index) in cases {
        assert_eq!(sisa_index(value), index, "{value}");
    }
}

/// Source: RTKLIB-EX source, read: the square of 0.01 times the index, of 0.5 + 0.02
/// (index - 50), of 1.0 + 0.04 (index - 75) and of 2.0 + 0.16 (index - 100) for the four
/// ranges, and the square of 500 m above 125. Expected values worked out by hand.
#[test]
fn sisa_variance_follows_the_c_ranges() {
    let cases = [
        (0, 0.0),
        (49, 0.49 * 0.49),
        (50, 0.5 * 0.5),
        (74, 0.98 * 0.98),
        (75, 1.0),
        (99, 1.96 * 1.96),
        (100, 4.0),
        (125, 36.0),
        (126, 250_000.0),
        (255, 250_000.0),
    ];
    for (index, variance) in cases {
        let got = sisa_variance(index);
        assert!((got - variance).abs() < 1e-9, "{index}: {got}");
    }
}

/// Outcome of `sisa_value`, by hand from the RTKLIB-EX source: 0.01 times the index,
/// 0.5 + 0.02 (index - 50), 1.0 + 0.04 (index - 75), 2.0 + 0.16 (index - 100); above 125
/// the value is `None` (RTKLIB-EX gives -1.0); the `None` is the rule of rtklib2.
#[test]
fn sisa_value_follows_the_c_ranges() {
    let cases = [
        (0, 0.0),
        (1, 0.01),
        (49, 0.49),
        (50, 0.5),
        (51, 0.52),
        (74, 0.98),
        (75, 1.0),
        (76, 1.04),
        (99, 1.96),
        (100, 2.0),
        (125, 6.0),
    ];
    for (index, value) in cases {
        let got = sisa_value(index).expect("a value for an index up to 125");
        assert!((got - value).abs() < 1e-12, "{index}: {got}");
    }
    assert_eq!(sisa_value(126), None);
    assert_eq!(sisa_value(255), None);
}

fn galileo_record(id: i32, toe: Time, ttr: Time, code: i32) -> Ephemeris {
    let mut eph = with_satellite(plain(5, id, toe, ttr), "E05");
    eph.code = code;
    eph
}

const INAV: i32 = 517;
const FNAV: i32 = 258;

/// Independent bit vectors for the Galileo F/NAV set of the sort and the duplicate rule
/// (source: RTKLIB-EX source, read).
#[test]
fn galileo_fnav_classification_uses_either_source_bit() {
    let time = week_time(0.0);
    for (satellite, code, expected) in [
        ("E05", 0, false),
        ("E05", 2, true),
        ("E05", 256, true),
        ("E05", 258, true),
        ("E05", 1, false),
        ("E05", 4, false),
        ("E05", 512, false),
        ("E05", 517, false),
        ("G05", 2, false),
        ("G05", 256, false),
    ] {
        let mut record = with_satellite(plain(5, 1, time, time), satellite);
        record.code = code;
        assert_eq!(
            record.is_galileo_fnav(),
            expected,
            "{satellite} code {code}"
        );
    }
}

/// Source: RTKLIB-EX source, read: a Galileo record with `toe` equal to
/// the time or after it is skipped; a record 1 s before is chosen, although the
/// record at the time is nearer. A GPS record with `toe` equal to the time is chosen
/// (the test is for Galileo only).
#[test]
fn galileo_record_at_the_time_is_skipped() {
    let time = week_time(100_000.0);
    let at = galileo_record(1, time, week_time(10.0), INAV);
    let before = galileo_record(2, time + (-1.0), week_time(20.0), INAV);
    let after = galileo_record(3, time + 1.0, week_time(30.0), INAV);
    let galileo = sat_of("E05");
    let nav = Navigation::new(vec![at.clone(), before.clone(), after.clone()], None);
    assert_eq!(nav.select(galileo, time).unwrap().iode, 2);
    let nav = Navigation::new(vec![at, after], None);
    assert!(nav.select(galileo, time).is_none());
    let nav = Navigation::new(vec![plain(5, 1, time, time)], None);
    assert!(nav.select(gps(5), time).is_some());
}

/// Source: RTKLIB-EX source, read: the largest `|toe - time|` of a candidate is
/// Galileo 14400 s, BeiDou 21601 s, QZSS and NavIC 7201 s. Each limit is tested at the
/// limit and 1 s above; the three limits differ, so a wrong table gives another
/// result.
#[test]
fn select_limit_of_each_system() {
    let time = week_time(300_000.0);
    let cases = [
        ("E05", 14400.0, "Galileo"),
        ("C06", 21601.0, "BeiDou"),
        ("J01", 7201.0, "QZSS"),
        ("I05", 7201.0, "NavIC"),
    ];
    for (id, limit, name) in cases {
        for sign in [-1.0, 1.0] {
            if id == "E05" && sign > 0.0 {
                continue; // a Galileo record after the time is never chosen
            }
            for (offset, found) in [(limit, true), (limit + 1.0, false)] {
                let toe = time + sign * offset;
                let eph = with_satellite(plain(5, 1, toe, toe), id);
                let nav = Navigation::new(vec![eph], None);
                assert_eq!(
                    nav.select(sat_of(id), time).is_some(),
                    found,
                    "{name} {}",
                    sign * offset
                );
            }
        }
    }
}

/// Source: RTKLIB-EX source, read: on equal distances the later record of the sorted
/// list wins. BeiDou: two `toe` at equal distance on both sides. Galileo: two records
/// with the same `toe`, one I/NAV and one F/NAV with the same `ttr` and `iode`: the
/// F/NAV record sorts later and wins, for both orders of the input.
#[test]
fn select_on_a_tie_picks_the_later_record_of_the_other_systems() {
    let time = week_time(300_000.0);
    for (ttr_before, ttr_after, expected) in [(10.0, 20.0, 2), (20.0, 10.0, 1)] {
        let before = with_satellite(plain(5, 1, time + (-100.0), week_time(ttr_before)), "C06");
        let after = with_satellite(plain(5, 2, time + 100.0, week_time(ttr_after)), "C06");
        let nav = Navigation::new(vec![before, after], None);
        assert_eq!(nav.select(sat_of("C06"), time).unwrap().iode, expected);
    }
    let toe = time + (-100.0);
    let inav = galileo_record(7, toe, week_time(10.0), INAV);
    let fnav = galileo_record(7, toe, week_time(10.0), FNAV);
    for records in [vec![inav.clone(), fnav.clone()], vec![fnav, inav]] {
        let nav = Navigation::new(records, None);
        assert_eq!(nav.ephemerides().len(), 2);
        assert_eq!(nav.select(sat_of("E05"), time).unwrap().code, FNAV);
    }
}

/// Source: RTKLIB-EX source, read: two Galileo records with the same `toe` and `iode`,
/// one I/NAV and one F/NAV, are both kept. They sort by `ttr`, so the earlier `ttr`
/// comes first (the F/NAV record first when it has the earlier `ttr`); on equal `ttr`
/// the I/NAV record comes first. The input order does not change the result.
#[test]
fn galileo_inav_and_fnav_are_both_kept_in_order() {
    let toe = week_time(5000.0);
    for (inav_ttr, fnav_ttr, first) in [(20.0, 10.0, FNAV), (10.0, 20.0, INAV), (10.0, 10.0, INAV)]
    {
        let inav = galileo_record(7, toe, week_time(inav_ttr), INAV);
        let fnav = galileo_record(7, toe, week_time(fnav_ttr), FNAV);
        for records in [vec![inav.clone(), fnav.clone()], vec![fnav, inav]] {
            let nav = Navigation::new(records, None);
            let codes: Vec<i32> = nav.ephemerides().iter().map(|e| e.code).collect();
            let second = if first == INAV { FNAV } else { INAV };
            assert_eq!(codes, vec![first, second], "ttr {inav_ttr} {fnav_ttr}");
        }
    }
}

/// Decoder array order differs from the sorted order: I/NAV comes before F/NAV even
/// when its transmission time is later. Source: RTKLIB-EX source, read.
#[test]
fn decoder_snapshot_preserves_tie_and_first_delay_until_insert_or_merge() {
    let time = week_time(300_000.0);
    let toe = time - 100.0;
    let mut inav = galileo_record(1, toe, week_time(20.0), INAV);
    let mut fnav = galileo_record(2, toe, week_time(10.0), FNAV);
    inav.group_delay = GroupDelay::Galileo {
        e1_e5a: 1e-9,
        e1_e5b: 2e-9,
    };
    fnav.group_delay = GroupDelay::Galileo {
        e1_e5a: 3e-9,
        e1_e5b: 0.0,
    };
    let records = vec![inav.clone(), fnav.clone(), fnav.clone()];
    let mut snapshot = Navigation::new(Vec::new(), None);
    snapshot.replace_ephemerides(records.clone());
    for nav in [&snapshot, &snapshot.clone()] {
        assert_eq!(nav.ephemerides(), records);
        assert_eq!(nav.select(sat_of("E05"), time).unwrap().code, FNAV);
        assert_eq!(
            nav.satellite_state(sat_of("E05"), time, 2.0e7)
                .unwrap()
                .group_delay,
            inav.group_delay
        );
    }
    let extra = plain(6, 3, toe, week_time(15.0));
    let expected = Navigation::new([records.clone(), vec![extra.clone()]].concat(), None);
    let mut inserted = snapshot.clone();
    inserted.insert(extra.clone());
    assert_eq!(
        inserted, expected,
        "insert normalizes before partition search"
    );
    let mut merged = snapshot.clone();
    merged.merge(Navigation::new(vec![extra.clone()], None));
    assert_eq!(merged, expected, "snapshot on left");
    let mut merged = Navigation::new(vec![extra], None);
    merged.merge(snapshot);
    assert_eq!(merged, expected, "snapshot on right");
    assert_eq!(expected.ephemerides().len(), 3, "duplicate removed");
    let mut same_data = Navigation::new(Vec::new(), None);
    same_data.replace_ephemerides(Vec::new());
    assert_eq!(same_data, Navigation::new(Vec::new(), None));
    same_data.replace_ephemerides(expected.ephemerides().to_vec());
    assert_eq!(
        same_data, expected,
        "cache mode does not change data equality"
    );
}

/// Two records of one GPS satellite with the same `toe` and `iode` are duplicates;
/// the one with the earlier `ttr` stays, for both orders of the input (the code
/// bits of GPS are not part of the key).
#[test]
fn gps_duplicate_keeps_the_earlier_ttr() {
    let toe = week_time(5000.0);
    let early = plain(5, 1, toe, week_time(10.0));
    let mut late = plain(5, 1, toe, week_time(20.0));
    late.code = 3;
    for records in [vec![early.clone(), late.clone()], vec![late, early.clone()]] {
        let nav = Navigation::new(records, None);
        assert_eq!(nav.ephemerides(), core::slice::from_ref(&early));
    }
}

/// Known difference D11; source of the C behaviour: RTKLIB-EX source, read. The
/// records A (satellite 5, `ttr` 100), B (satellite 6, `ttr` 100) and A2 (satellite 5,
/// `ttr` 101) sort as A, B, A2. C compares A2 with the last kept record B, so it keeps
/// all three; this code removes A2. A record with another `iode` stays (it is not a
/// duplicate). `insert` of the earlier twin after the later one leaves the earlier
/// one; `insert` of the later one changes nothing. Expected values follow the rule of
/// rtklib2 for known difference D11 (see the documentation of `Navigation::new`).
#[test]
fn d11_removes_a_twin_that_is_not_next_to_its_pair() {
    let toe = week_time(5000.0);
    let a = plain(5, 1, toe, week_time(100.0));
    let b = plain(6, 2, toe, week_time(100.0));
    let a2 = plain(5, 1, toe, week_time(101.0));
    let other_iode = plain(5, 9, toe, week_time(102.0));
    let nav = Navigation::new(
        vec![a2.clone(), other_iode.clone(), b.clone(), a.clone()],
        None,
    );
    assert_eq!(
        nav.ephemerides(),
        &[a.clone(), b.clone(), other_iode.clone()]
    );

    let mut nav = Navigation::new(vec![a2.clone(), b.clone()], None);
    nav.insert(a.clone());
    assert_eq!(nav.ephemerides(), &[a.clone(), b.clone()]);
    nav.insert(a2);
    assert_eq!(nav.ephemerides(), &[a, b]);
}

/// Known difference D11 on real records of the navigation file
/// `testdata/rinex/STR100AUS_R_20263000000_01D_MN.rnx`: E23 has two I/NAV records for
/// `toe` 00:30:00 (GPS time 1800 s of the day) with IODnav 37, file lines 689 and 713,
/// 1 s apart in `ttr` (`testdata/reference/commands.txt`, section 9 (b)). C keeps
/// both, because records of other satellites sort between them; this code keeps the
/// one of line 689, which has the earlier `ttr`. Expected values follow the rule of
/// rtklib2 for known difference D11 (see the documentation of `Navigation::new`).
#[test]
fn d11_on_the_twins_of_the_navigation_file() {
    let case = STR1_CASES.iter().find(|c| c.satellite == "E23").unwrap();
    let all: Vec<Ephemeris> = case.records.iter().map(|r| decode(r)).collect();
    let twins: Vec<&Ephemeris> = all
        .iter()
        .filter(|e| e.iode == 37 && e.code == INAV)
        .collect();
    assert_eq!(twins.len(), 2);
    assert_eq!(twins[1].ttr - twins[0].ttr, 1.0);
    // the twins differ only in `ttr` and the group delay (file data fields 25 to 27)
    let mut same = twins[1].clone();
    same.ttr = twins[0].ttr;
    same.group_delay = twins[0].group_delay;
    assert_eq!(&same, twins[0]);
    assert_ne!(twins[1].group_delay, twins[0].group_delay);
    let nav = Navigation::new(all.clone(), None);
    let kept: Vec<&Ephemeris> = nav
        .ephemerides()
        .iter()
        .filter(|e| e.iode == 37 && e.code == INAV)
        .collect();
    assert_eq!(kept, vec![twins[0]]);
    assert_eq!(nav.ephemerides().len(), all.len() - 1);
}

/// For a mix of real records (all records of `STR1_CASES`, with twin pairs) and
/// made-up duplicates: `Navigation::new` of all records, a chain of `insert` calls
/// in the input order, in the reverse order and in an interleaved order, and `merge`
/// of two parts in both directions give the same list.
#[test]
fn insert_and_merge_give_the_list_of_new() {
    let mut all: Vec<Ephemeris> = Vec::new();
    for case in &STR1_CASES {
        all.extend(case.records.iter().map(|r| decode(r)));
    }
    // duplicates: a later copy (ttr + 5 s) of three records and an exact copy
    for index in [0, 7, 20] {
        let mut late = all[index].clone();
        late.ttr = late.ttr + 5.0;
        all.push(late);
    }
    all.push(all[3].clone());
    let toe = week_time(5000.0);
    all.push(plain(5, 1, toe, week_time(10.0)));
    all.push(plain(5, 1, toe, week_time(20.0)));
    let expected = Navigation::new(all.clone(), None);
    assert!(expected.ephemerides().len() < all.len());

    let by_insert = |records: &[Ephemeris]| {
        let mut nav = Navigation::new(Vec::new(), None);
        for record in records {
            nav.insert(record.clone());
        }
        nav
    };
    let mut reversed = all.clone();
    reversed.reverse();
    let mut interleaved: Vec<Ephemeris> = all.iter().step_by(2).cloned().collect();
    interleaved.extend(all.iter().skip(1).step_by(2).cloned());
    for order in [&all, &reversed, &interleaved] {
        assert_eq!(by_insert(order).ephemerides(), expected.ephemerides());
    }
    let (first, second) = all.split_at(all.len() / 2);
    let mut a = Navigation::new(first.to_vec(), None);
    a.merge(Navigation::new(second.to_vec(), None));
    assert_eq!(a.ephemerides(), expected.ephemerides());
    let mut b = Navigation::new(second.to_vec(), None);
    b.merge(Navigation::new(first.to_vec(), None));
    assert_eq!(b.ephemerides(), expected.ephemerides());
}

/// Two records with equal sort keys and equal duplicate keys but another `f0`: the
/// one that is given first stays, for `insert`, `merge` and `Navigation::new`. The
/// rustdoc of `Navigation::new` states this rule. The two records differ in a field
/// that is not part of a key, so the test sees which one stays. The rule is the stable
/// sort of known difference K9 (see the documentation of `Navigation::new`); the sort of
/// RTKLIB-EX is not stable, so there the record that stays is not defined.
#[test]
fn equal_keys_keep_the_record_that_was_given_first() {
    let toe = week_time(5000.0);
    let first = plain(5, 1, toe, week_time(10.0));
    let mut second = first.clone();
    second.f0 = 1.0e-4;
    assert_ne!(first, second);
    for (a, b) in [(&first, &second), (&second, &first)] {
        let mut nav = Navigation::new(Vec::new(), None);
        nav.insert(a.clone());
        nav.insert(b.clone());
        assert_eq!(nav.ephemerides(), core::slice::from_ref(a));
        let by_new = Navigation::new(vec![a.clone(), b.clone()], None);
        assert_eq!(by_new.ephemerides(), core::slice::from_ref(a));
        let mut merged = Navigation::new(vec![a.clone()], None);
        merged.merge(Navigation::new(vec![b.clone()], None));
        assert_eq!(merged.ephemerides(), core::slice::from_ref(a));
    }
}

/// Source: RTKLIB-EX source, read: the files are read in order and the parameters of a
/// later header overwrite the earlier ones; a file without parameters leaves them. So
/// `other` replaces the parameters of `self` when it has some, and `self` keeps its
/// own when `other` has none.
#[test]
fn merge_takes_the_klobuchar_parameters_of_the_last_file_that_has_them() {
    let first = Klobuchar::DEFAULT;
    let second = Klobuchar {
        alpha: [1.0e-8, 2.0e-8, 3.0e-8, 4.0e-8],
        beta: [1.0e5, 2.0e5, 3.0e5, 4.0e5],
    };
    let merged = |own: Option<Klobuchar>, other: Option<Klobuchar>| {
        let mut nav = Navigation::new(Vec::new(), own);
        nav.merge(Navigation::new(Vec::new(), other));
        nav.klobuchar().copied()
    };
    assert_eq!(merged(Some(first), Some(second)), Some(second));
    assert_eq!(merged(Some(first), None), Some(first));
    assert_eq!(merged(None, Some(second)), Some(second));
    assert_eq!(merged(None, None), None);
}

/// The parameters of QZSS follow the rule of those of GPS, apart from them: the last
/// file that has them wins, a file without them leaves them, and stores that differ
/// only in them are not equal.
#[test]
fn merge_takes_the_qzss_parameters_of_the_last_file_that_has_them() {
    let gps = Klobuchar::DEFAULT;
    let first = Klobuchar {
        alpha: [1.0e-8, 2.0e-8, 3.0e-8, 4.0e-8],
        beta: [1.0e5, 2.0e5, 3.0e5, 4.0e5],
    };
    let second = Klobuchar {
        alpha: [5.0e-8, 6.0e-8, 7.0e-8, 8.0e-8],
        beta: [5.0e5, 6.0e5, 7.0e5, 8.0e5],
    };
    let store = |qzss: Option<Klobuchar>| {
        let mut nav = Navigation::new(Vec::new(), Some(gps));
        nav.set_qzss_klobuchar(qzss);
        nav
    };
    let merged = |own: Option<Klobuchar>, other: Option<Klobuchar>| {
        let mut nav = store(own);
        nav.merge(store(other));
        assert_eq!(nav.klobuchar(), Some(&gps));
        nav.qzss_klobuchar().copied()
    };
    assert_eq!(merged(Some(first), Some(second)), Some(second));
    assert_eq!(merged(Some(first), None), Some(first));
    assert_eq!(merged(None, Some(second)), Some(second));
    assert_eq!(merged(None, None), None);
    assert_eq!(store(Some(first)), store(Some(first)));
    assert_ne!(store(Some(first)), store(Some(second)));
    assert_ne!(store(Some(first)), store(None));
}

/// Source: RTKLIB-EX source, read: the group delay is the one of the first
/// record of the satellite in the sorted list, not of the record that the selection chose.
/// G05 has two records (TGD 1e-8 s with the earlier `ttr`, 2e-8 s with the later
/// one); at the `toe` of the later one it is chosen, and the state has the group
/// delay of the earlier one. A record of G06 with an even earlier `ttr` has another
/// delay and must not be taken (the first record of the list is not the first of the
/// satellite). Records of a Galileo satellite give the same rule for the Galileo
/// variant. A record that is inserted with an earlier `ttr` becomes the first one.
#[test]
fn group_delay_comes_from_the_first_record_of_the_satellite() {
    let toe_a = week_time(100_000.0);
    let toe_b = week_time(103_600.0);
    let with_delay = |mut eph: Ephemeris, delay: f64| {
        eph.group_delay = GroupDelay::Tgd(delay);
        eph
    };
    let first = with_delay(plain(5, 1, toe_a, week_time(10.0)), 1e-8);
    let second = with_delay(plain(5, 2, toe_b, week_time(20.0)), 2e-8);
    let other_sat = with_delay(plain(6, 3, toe_a, week_time(5.0)), 3e-8);
    let mut nav = Navigation::new(vec![second, other_sat, first], None);
    assert_eq!(nav.ephemerides()[0].satellite, gps(6));
    let state = nav.satellite_state(gps(5), toe_b, 2.0e7).unwrap();
    assert_eq!(nav.select(gps(5), toe_b).unwrap().iode, 2);
    assert_eq!(state.group_delay, GroupDelay::Tgd(1e-8));
    let earlier = with_delay(plain(5, 4, toe_a, week_time(1.0)), 4e-8);
    nav.insert(earlier);
    let state = nav.satellite_state(gps(5), toe_b, 2.0e7).unwrap();
    assert_eq!(state.group_delay, GroupDelay::Tgd(4e-8));

    // Galileo: the first record has other BGD values than the chosen one
    let delay = |a: f64, b: f64| GroupDelay::Galileo {
        e1_e5a: a,
        e1_e5b: b,
    };
    let mut e_first = galileo_record(1, toe_a, week_time(10.0), INAV);
    e_first.group_delay = delay(1e-9, 2e-9);
    let mut e_second = galileo_record(2, toe_b + (-1.0), week_time(20.0), FNAV);
    e_second.group_delay = delay(3e-9, 0.0);
    let nav = Navigation::new(vec![e_second, e_first], None);
    let state = nav.satellite_state(sat_of("E05"), toe_b, 2.0e7).unwrap();
    assert_eq!(nav.select(sat_of("E05"), toe_b).unwrap().iode, 2);
    assert_eq!(state.group_delay, delay(1e-9, 2e-9));
}

/// Source: the stored navigation file
/// `testdata/rinex/STR100AUS_R_20263000000_01D_MN.rnx`. The records are copied from
/// it; `svh` is the value of the file (value 24). E14: line 829 (I/NAV) has 130, line
/// 877 (F/NAV) has 16; J04 has 16, J09 has 55, J02 has 1 (file lines 117, 101, 77);
/// G15 has 63 (line 19493). The health is the value of the selected record, no rule is
/// applied to it.
#[test]
fn health_is_the_value_of_the_file() {
    let state_of = |records: &[&Record], id: &str| {
        let case = STR1_CASES.iter().find(|c| c.satellite == id).unwrap();
        let epoch = Time::from_calendar(CalendarFields::from_raw(case.epoch)).unwrap();
        navigation_of(records)
            .satellite_state(sat_of(id), epoch, case.pr)
            .unwrap()
    };
    assert_eq!(state_of(&[&L829], "E14").health, 130);
    assert_eq!(state_of(&[&L877], "E14").health, 16);
    assert_eq!(state_of(&[&L117], "J04").health, 16);
    assert_eq!(state_of(&[&L101], "J09").health, 55);
    assert_eq!(state_of(&[&L77], "J02").health, 1);
    let g15 = decode(&L19493);
    assert_eq!(g15.satellite, gps(15));
    let nav = Navigation::new(vec![g15.clone()], None);
    assert_eq!(
        nav.satellite_state(gps(15), g15.toe, 2.2e7).unwrap().health,
        63
    );
}

/// Source: RTKLIB-EX source, read: the velocity and the clock drift are the
/// differences of the values at the transmission time and 1 ms later, divided by 1 ms.
/// A GPS record with a circular orbit in the equator plane (`e = 0`, `i0 = 0`, no
/// corrections, `omg = m0 = omg0 = toes = 0`) and `toe` at the transmission time moves
/// on a circle in ECEF with the angular rate `n - OMGE`, `n = sqrt(MU_GPS / a^3)`,
/// from the x axis in the +y direction. The velocity is `a * (n - OMGE)` along +y,
/// worked out by hand; the 1 ms difference adds at most
/// `0.5 * a * (n - OMGE)^2 * 1e-3` = 7e-5 m/s. The clock has `f0` and `f1` only, so
/// the drift is `f1` (`e = 0`, so the relativity term is 0).
#[test]
fn velocity_and_clock_drift_are_one_millisecond_differences() {
    let toe = week_time(100_000.0);
    let mut eph = plain(5, 1, toe, toe);
    eph.e = 0.0;
    eph.i0 = 0.0;
    eph.omg = 0.0;
    eph.m0 = 0.0;
    eph.omg0 = 0.0;
    eph.f0 = 1.0e-4;
    eph.f1 = 5.0e-12;
    let nav = Navigation::new(vec![eph.clone()], None);
    // the transmission time is `toe` when the clock bias is taken into account:
    // t = toe - dt, so use the time that gives `toe` exactly
    let dt = eph.clock_bias(toe);
    let state = nav.satellite_state(gps(5), toe + dt, 0.0).unwrap();
    let n = (3.9860050E14_f64 / (eph.a * eph.a * eph.a)).sqrt();
    let speed = eph.a * (n - OMGE);
    // the position is on the x axis at the transmission time (within the clock step)
    let rate = n - OMGE;
    let angle = rate * (state.transmit_time - toe);
    let want = [-speed * angle.sin(), speed * angle.cos(), 0.0];
    for (got, want) in state.velocity.iter().zip(&want) {
        assert!((got - want).abs() < 1e-3, "{got} {want}");
    }
    assert!(
        (state.clock_drift - eph.f1).abs() < 1e-14,
        "{}",
        state.clock_drift
    );
}

/// Source: RTKLIB-EX source, read: it selects the record with a selection time and
/// takes the transmission time from the observation time. Two GPS records of one
/// satellite with `toe` 2 h apart and different mean anomalies: the selection time at
/// the first and the time at the second gives the state of the first record, which is
/// the state that a store with the first record only gives for that time; the second
/// record would give another state.
#[test]
fn satellite_state_at_selects_with_the_selection_time() {
    let toe_a = week_time(100_000.0);
    let toe_b = week_time(107_200.0);
    let first = plain(5, 1, toe_a, toe_a);
    let mut second = plain(5, 2, toe_b, toe_b);
    second.m0 = 2.0;
    let both = Navigation::new(vec![first.clone(), second], None);
    let only_first = Navigation::new(vec![first], None);
    let pr = 2.0e7;
    let state = both.satellite_state_at(gps(5), toe_a + 10.0, toe_b, pr);
    // |toe_a - toe_b| is 7200 s, inside the limit of 7201 s
    let want = only_first.satellite_state(gps(5), toe_b, pr).unwrap();
    assert_eq!(state, Some(want));
    let selected_by_time = both.satellite_state(gps(5), toe_b, pr).unwrap();
    assert!(
        axis_difference(
            want.position.as_array(),
            selected_by_time.position.as_array()
        ) > 1.0
    );
    // outside the window of the selection time: no record, even if `time` is inside
    assert_eq!(
        both.satellite_state_at(gps(5), toe_a + 20_000.0, toe_b, pr),
        None
    );
}

/// Source: RTKLIB-EX source, read. The same for GLONASS (limit 1800 s): the time that
/// selects is at the record, the time of the transmission is 2000 s later.
#[test]
fn satellite_state_at_selects_a_glonass_record_with_the_selection_time() {
    let toe = week_time(300_000.0);
    let mut nav = Navigation::new(Vec::new(), None);
    nav.insert_glonass(glonass_plain(5, 1, toe, toe));
    let later = toe + 2000.0;
    assert_eq!(nav.satellite_state(glo(5), later, 2.0e7), None);
    let state = nav.satellite_state_at(glo(5), toe, later, 2.0e7).unwrap();
    let same = nav.satellite_state(glo(5), toe, 2.0e7).unwrap();
    // 2000 s later, the transmission time moves by 2000 s
    assert!((state.transmit_time - same.transmit_time - 2000.0).abs() < 1e-6);
}

/// With equal times `satellite_state_at` is `satellite_state`, for every input of the
/// trace tests of GPS, of the other Kepler systems and of GLONASS.
#[test]
fn satellite_state_at_with_equal_times_is_satellite_state() {
    let nav = trace_navigation();
    for c in &CASES {
        let epoch = Time::from_calendar(CalendarFields::from_raw(c.epoch)).unwrap();
        let sat = gps(c.prn);
        let state = nav.satellite_state(sat, epoch, c.pr);
        assert!(state.is_some());
        assert_eq!(nav.satellite_state_at(sat, epoch, epoch, c.pr), state);
    }
    for case in &STR1_CASES {
        let nav = navigation_of(case.records);
        let epoch = Time::from_calendar(CalendarFields::from_raw(case.epoch)).unwrap();
        let sat = sat_of(case.satellite);
        let state = nav.satellite_state(sat, epoch, case.pr);
        assert!(state.is_some());
        assert_eq!(nav.satellite_state_at(sat, epoch, epoch, case.pr), state);
    }
    for case in &GLONASS_CASES {
        let nav = glonass_navigation_of(case.records);
        let epoch = Time::from_calendar(CalendarFields::from_raw(case.epoch)).unwrap();
        let sat = sat_of(case.satellite);
        let state = nav.satellite_state(sat, epoch, case.pr);
        assert!(state.is_some());
        assert_eq!(nav.satellite_state_at(sat, epoch, epoch, case.pr), state);
    }
}

// ---- Tests for GLONASS ----

/// Version of the stored navigation file (RINEX 3.04, header line `RINEX VERSION / TYPE`).
const STR1_NAV_VERSION: f64 = 3.04;

/// Makes a `GlonassEphemeris` from the values of a navigation record, as RTKLIB-EX
/// does. This is the one owner of the map in the tests. `toc` is the time of clock as
/// the file writes it (UTC, read as a time of GPS scale) and `d` holds values 0 to
/// 14 (and to 18 for a version of 3.05 or later). The steps:
/// - `toc` is rounded to 15 minutes in its GPS week;
/// - `tof` is value 2 (RINEX 2) or value 2 modulo one day (RINEX 3) on the day of
///   the unrounded `toc`, moved to the day of the rounded `toc`;
/// - `toe` and `tof` go from UTC to GPS time;
/// - `iode` comes from the time of the week before the rounding;
/// - `taun` is minus value 0, `gamn` is value 1, position, velocity and acceleration in km
///   to m, `svh`, channel and age;
/// - a version of 3.05 or later sets `flags`, `dtaun`, `sva` and the high health bit; an
///   older version leaves `None` (RTKLIB-EX leaves 0 there);
/// - a channel above 128 loses 256.
fn glonass_of(satellite: Satellite, toc: Time, version: f64, d: &[f64]) -> GlonassEphemeris {
    let (week, tow) = toc.to_gps_week();
    let rounded = Time::from_gps_week(week, ((tow + 450.0) / 900.0).floor() * 900.0).unwrap();
    let day_of_week = (tow / 86400.0).floor();
    let time_of_day = if version <= 2.99 {
        d[2]
    } else {
        d[2] % 86400.0
    };
    let tof = Time::from_gps_week(week, time_of_day + day_of_week * 86400.0)
        .unwrap()
        .adjust_day(rounded);
    let mut svh = d[6] as i32;
    let mut channel = d[10] as i32;
    let (flags, dtaun, sva) = if version >= 3.05 {
        svh |= (d[18] as i32) << 1;
        (Some(d[15] as i32), Some(d[16]), Some(d[17] as i32))
    } else {
        (None, None, None)
    };
    if channel > 128 {
        channel -= 256;
    }
    GlonassEphemeris {
        satellite,
        iode: ((tow + 10800.0) % 86400.0 / 900.0 + 0.5) as i32,
        channel,
        svh: svh as u32,
        sva,
        age: d[14] as i32,
        flags,
        toe: rounded.utc_to_gps(),
        tof: tof.utc_to_gps(),
        position: EcefPosition::from_raw([d[3] * 1e3, d[7] * 1e3, d[11] * 1e3]),
        velocity: [d[4] * 1e3, d[8] * 1e3, d[12] * 1e3],
        acceleration: [d[5] * 1e3, d[9] * 1e3, d[13] * 1e3],
        taun: -d[0],
        gamn: d[1],
        dtaun,
    }
}

/// Makes a `GlonassEphemeris` from the 4 lines of a record of the stored file.
fn decode_glonass(record: &GlonassRecord) -> GlonassEphemeris {
    let (satellite, toc, data) = record_values(&record.lines);
    glonass_of(satellite, toc, STR1_NAV_VERSION, &data)
}

fn glonass_navigation_of(records: &[&GlonassRecord]) -> Navigation {
    let mut nav = Navigation::new(Vec::new(), None);
    for record in records {
        nav.insert_glonass(decode_glonass(record));
    }
    nav
}

fn glo(prn: u8) -> Satellite {
    Satellite::new(System::Glonass, prn).unwrap()
}

/// A GLONASS record for the tests of rules. `id` is stored in `iode`. The orbit and the
/// other values are those of the file record R15 at 00:15 (file lines 133 to 136),
/// mapped by `decode_glonass`; the satellite, `iode`, `toe`, `tof` and the channel
/// (1) are set by the arguments, and `taun` and `gamn` are 0, so that a test of
/// the clock sets the values it needs.
fn glonass_plain(prn: u8, id: i32, toe: Time, tof: Time) -> GlonassEphemeris {
    GlonassEphemeris {
        satellite: glo(prn),
        iode: id,
        channel: 1,
        toe,
        tof,
        taun: 0.0,
        gamn: 0.0,
        ..decode_glonass(&L133)
    }
}

fn glonass_ids(nav: &Navigation) -> Vec<i32> {
    nav.glonass_ephemerides().iter().map(|e| e.iode).collect()
}

/// The map of `glonass_of` on the first record of the stored file, worked out by hand
/// from the RTKLIB-EX rules. R15, file lines 133 to 136: time of clock 00:15:00,
/// value 2 is 172800 (Tuesday 00:00:00 of the week, so `tof` is the day start), the
/// week time of `toc` is 173700 s. `toe` is 00:15:00 and `tof` 00:00:00 plus the 18
/// leap seconds of 2026; `iode` is (173700 + 10800) mod 86400 / 900 = 13 (11700 /
/// 900); `taun` is minus the first value; km become m; the channel is value 10, 0
/// (R15, line 135); R14 (lines 149 to 152) has -7 and R17 (lines 137 to 140) has 4.
#[test]
fn glonass_record_fields_follow_decode_geph() {
    let r15 = decode_glonass(&L133);
    let toc = Time::from_calendar(CalendarFields::from_raw([
        2026.0, 10.0, 27.0, 0.0, 15.0, 0.0,
    ]))
    .unwrap();
    let midnight = Time::from_calendar(CalendarFields::from_raw([
        2026.0, 10.0, 27.0, 0.0, 0.0, 0.0,
    ]))
    .unwrap();
    assert_eq!(r15.satellite, glo(15));
    assert_eq!(r15.toe - toc, 18.0);
    assert_eq!(r15.tof - midnight, 18.0);
    assert_eq!(r15.iode, 13);
    assert_eq!(r15.taun, -5.088094621897E-05);
    assert_eq!(r15.gamn, -0.0);
    assert_eq!(
        r15.position.into_array(),
        [
            -1.739834082031E+04 * 1e3,
            1.591049316406E+04 * 1e3,
            -9.738991210938E+03 * 1e3
        ]
    );
    assert_eq!(r15.velocity[0], -1.076172828674E+00 * 1e3);
    assert_eq!(r15.acceleration[2], -9.313225746155E-10 * 1e3);
    assert_eq!((r15.svh, r15.channel, r15.age), (0, 0, 0));
    assert_eq!((r15.sva, r15.flags, r15.dtaun), (None, None, None));
    assert_eq!(decode_glonass(&L149).channel, -7);
    assert_eq!(decode_glonass(&L137).channel, 4);
    // the record of the next toc: 00:45:00, value 2, 174600, is 00:30:00 of the day
    // (174600 - 2 * 86400 = 1800)
    let next = decode_glonass(&L569);
    assert_eq!(next.toe - r15.toe, 1800.0);
    assert_eq!(next.iode, 15);
    // the values for a file of version 3.05 or later and the channel above 128
    let mut data = vec![0.0; 19];
    data[10] = 254.0;
    data[15] = 3.0;
    data[16] = 2.0e-9;
    data[17] = 4.0;
    data[18] = 1.0;
    let late = glonass_of(glo(5), toc, 3.05, &data);
    assert_eq!(late.channel, -2);
    assert_eq!(late.svh, 2);
    assert_eq!(
        (late.flags, late.dtaun, late.sva),
        (Some(3), Some(2.0e-9), Some(4))
    );
    assert_eq!(glonass_of(glo(5), toc, 3.04, &data).svh, 0);
}

/// The GLONASS orbit of RTKLIB-EX written once more in the test from the C source,
/// with the step `step` in place of the step of 60 s. It uses `sqrt`, `+`, `-`, `*`
/// and `/` only.
fn c_orbit(eph: &GlonassEphemeris, time: Time, step: f64) -> [f64; 3] {
    fn deq(x: &[f64; 6], acc: &[f64; 3]) -> [f64; 6] {
        let r2 = x[0] * x[0] + x[1] * x[1] + x[2] * x[2];
        let r3 = r2 * r2.sqrt();
        let omg2 = 7.292115E-5_f64 * 7.292115E-5_f64;
        if r2 <= 0.0 {
            return [0.0; 6];
        }
        let a = 1.5 * 1.0826257E-3 * 3.9860044E14 * (6378136.0_f64 * 6378136.0) / r2 / r3;
        let b = 5.0 * x[2] * x[2] / r2;
        let c = -3.9860044E14 / r3 - a * (1.0 - b);
        [
            x[3],
            x[4],
            x[5],
            (c + omg2) * x[0] + 2.0 * 7.292115E-5 * x[4] + acc[0],
            (c + omg2) * x[1] - 2.0 * 7.292115E-5 * x[3] + acc[1],
            (c - 2.0 * a) * x[2] + acc[2],
        ]
    }
    fn glorbit(t: f64, x: &mut [f64; 6], acc: &[f64; 3]) {
        let k1 = deq(x, acc);
        let w1: [f64; 6] = core::array::from_fn(|i| x[i] + k1[i] * t / 2.0);
        let k2 = deq(&w1, acc);
        let w2: [f64; 6] = core::array::from_fn(|i| x[i] + k2[i] * t / 2.0);
        let k3 = deq(&w2, acc);
        let w3: [f64; 6] = core::array::from_fn(|i| x[i] + k3[i] * t);
        let k4 = deq(&w3, acc);
        for (i, xi) in x.iter_mut().enumerate() {
            *xi += (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]) * t / 6.0;
        }
    }
    let mut t = time - eph.toe;
    let mut x: [f64; 6] = core::array::from_fn(|i| {
        if i < 3 {
            eph.position.as_array()[i]
        } else {
            eph.velocity[i - 3]
        }
    });
    let mut tt = if t < 0.0 { -step } else { step };
    while t.abs() > 1E-9 {
        if t.abs() < step {
            tt = t;
        }
        glorbit(tt, &mut x, &eph.acceleration);
        t -= tt;
    }
    [x[0], x[1], x[2]]
}

/// Largest difference of one axis (m) of two positions.
fn axis_difference(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0_f64, |largest, difference| {
            if largest.is_finite() && difference.is_finite() {
                largest.max(difference)
            } else {
                f64::NAN
            }
        })
}

#[test]
fn axis_difference_keeps_finite_limits() {
    let equal = [1.0, -2.0, 3.0];
    assert_eq!(axis_difference(&equal, &equal), 0.0);
    let outside = f64::from_bits(POSITION_BOUND.to_bits() + 1);
    for axis in 0..3 {
        for sign in [-1.0, 1.0] {
            let mut position = [0.0; 3];
            position[axis] = sign * POSITION_BOUND;
            assert_eq!(axis_difference(&position, &[0.0; 3]), POSITION_BOUND);
            position[axis] = sign * outside;
            assert!(axis_difference(&position, &[0.0; 3]) > POSITION_BOUND);
        }
    }
}

/// Made-up inputs. Invalid differences cannot meet a bound or show separation.
#[test]
fn axis_difference_rejects_nonfinite_comparisons() {
    let mut accepted = 0;
    let mut check = |a: &[f64; 3], b: &[f64; 3]| {
        for (a, b) in [(a, b), (b, a)] {
            let difference = axis_difference(a, b);
            let within = difference <= POSITION_BOUND;
            let separated = difference > 1.0;
            let glonass_separated = difference > 100.0 * POSITION_BOUND;
            accepted += usize::from(within || separated || glonass_separated);
        }
    };
    for axis in 0..3 {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut position = [0.0; 3];
            position[axis] = value;
            check(&position, &[0.0; 3]);
        }
        for finite in [2.0, 0.5] {
            let mut position = [finite; 3];
            position[axis] = f64::NAN;
            check(&position, &[0.0; 3]);
        }
    }
    check(&[f64::NAN; 3], &[0.0; 3]);
    check(&[f64::MAX, 0.0, 0.0], &[-f64::MAX, 0.0, 0.0]);
    assert_eq!(accepted, 0);
}

/// Expected values: the lines `4 satposs` of
/// `testdata/reference/spp_multi_str1_trace.txt` named in `str1_data.rs`, made by the C
/// program. The records are copied from the navigation file and mapped as RTKLIB-EX does.
/// The cases: R14 before the `toe` of its record (about -918 s, 15 full steps and a short
/// one), R15 after it (about +162 s), R17 18 s before it (one short backward step), R15
/// 12 s after it (one short forward step) and R15 at 00:30:30, where the record of 00:45
/// is chosen (about -888 s). The transmission time has a fraction, so no case has a time
/// difference that is a multiple of 60 s. Each case also holds the other record: it is
/// not chosen, and its position at the same time is at least 0.1 m away from the trace
/// line (the cases give 0.4 to 2.2 m, the bound is 1e-3 m), so a wrong choice would show.
#[test]
fn glonass_state_matches_the_c_trace() {
    let mut worst = [0.0_f64; 3];
    for case in &GLONASS_CASES {
        let nav = glonass_navigation_of(case.records);
        let epoch = Time::from_calendar(CalendarFields::from_raw(case.epoch)).unwrap();
        let sat = sat_of(case.satellite);
        let eph = nav.select_glonass(sat, epoch).unwrap();
        let state = nav.satellite_state(sat, epoch, case.pr).unwrap();
        let t = state.transmit_time - eph.toe;
        let what = |name: &str| format!("{} line {} {name}", case.satellite, case.trace_line);
        println!(
            "{} trace line {}: toe {} s from the transmission time",
            case.satellite, case.trace_line, -t
        );
        assert!((t % 60.0).abs() > 1e-3 && (t % 60.0).abs() < 60.0 - 1e-3);
        let position = axis_difference(state.position.as_array(), &case.rs);
        let clock = (state.clock_bias * 1e9 - case.dts).abs();
        let variance = (state.variance - case.var).abs();
        println!("  position {position:e} m, dts {clock:e} ns, var {variance:e}");
        worst[0] = worst[0].max(position);
        worst[1] = worst[1].max(clock);
        worst[2] = worst[2].max(variance);
        assert!(position <= POSITION_BOUND, "{}", what("rs"));
        assert!(clock <= CLOCK_BOUND, "{}", what("dts"));
        assert!(variance <= VARIANCE_BOUND, "{}", what("var"));
        let dt = eph.clock_bias(epoch + (-case.pr / CLIGHT));
        assert!((dt - case.dt).abs() <= 5e-10 + 1e-15, "{}", what("dt"));
        assert!(
            (state.transmit_time.frac() - case.time).abs() <= 5e-10 + 1e-12,
            "{}",
            what("time")
        );
        assert_eq!(state.health, 0);
        assert_eq!(state.group_delay, GroupDelay::Glonass { dtaun: None });

        // the other record gives another position at the same time
        let others: Vec<GlonassEphemeris> = case
            .records
            .iter()
            .map(|r| decode_glonass(r))
            .filter(|e| e.toe != eph.toe)
            .collect();
        assert_eq!(others.len(), 1);
        let wrong = others[0].position(state.transmit_time).position;
        let wrong_by = axis_difference(wrong.as_array(), &case.rs);
        println!("  the other record is {wrong_by:e} m away");
        assert!(wrong_by > 100.0 * POSITION_BOUND, "{}", what("other"));
    }
    println!(
        "largest differences: position {:e} m, dts {:e} ns, var {:e}",
        worst[0], worst[1], worst[2]
    );
}

/// A selected record with a valid clock gives a state for a nonfinite pseudorange.
/// The public contract and the guard for nonfinite time require NaN on all three axes.
#[test]
fn glonass_nonfinite_pseudorange_gives_a_nan_position() {
    let case = &GLONASS_CASES[0];
    let nav = glonass_navigation_of(case.records);
    let epoch = Time::from_calendar(CalendarFields::from_raw(case.epoch)).unwrap();
    let satellite = sat_of(case.satellite);
    let finite = nav.satellite_state(satellite, epoch, case.pr).unwrap();
    assert!(finite.position.as_array().iter().all(|x| x.is_finite()));
    assert!(finite.clock_bias.is_finite());
    assert_eq!(finite.health, 0);
    for pseudorange in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let state = nav
            .satellite_state(satellite, epoch, pseudorange)
            .expect("a valid selected GLONASS record gives a state");
        assert!(
            state.position.as_array().iter().all(|x| x.is_nan()),
            "{pseudorange}"
        );
    }
}

/// The steps of C are 60 s and a last short step, forward or back. The test uses a record
/// of the file (R15, line 133) and the orbit of the test transcription `c_orbit`: 120 s
/// are two full steps, 90 s and -90 s have a short step of 30 s, 12 s and -18 s are one
/// short step. The trace has no time difference of exactly 120 s (its times have a
/// fraction), so this expected value is the transcription of the C source, not a trace
/// value. The values are equal to the last bit: the orbit uses `+`, `-`, `*`, `/` and
/// `sqrt` only. A single step of 120 s or steps of 30 s give another result (the
/// difference is below the bound of the trace tests, so the test compares the bits).
#[test]
fn glonass_orbit_uses_steps_of_60_seconds() {
    let eph = decode_glonass(&L133);
    for offset in [120.0, -120.0, 90.0, -90.0, 12.0, -18.0, 60.0, 600.0, 0.0] {
        let got = eph.position(eph.toe + offset).position;
        let want = c_orbit(&eph, eph.toe + offset, 60.0);
        assert_eq!(got.into_array(), want, "offset {offset}");
    }
    assert_eq!(eph.position(eph.toe).position, eph.position);
    let two_steps = eph.position(eph.toe + 120.0).position.into_array();
    let one_step = c_orbit(&eph, eph.toe + 120.0, 120.0);
    let steps_of_30 = c_orbit(&eph, eph.toe + 120.0, 30.0);
    assert_ne!(two_steps, one_step);
    assert_ne!(two_steps, steps_of_30);
    println!(
        "120 s: one step of 120 s differs by {:e} m, steps of 30 s by {:e} m",
        axis_difference(&two_steps, &one_step),
        axis_difference(&two_steps, &steps_of_30)
    );
}

/// Source: RTKLIB-EX source, read: the candidate has `|toe - time|` of at most 1800 s, not
/// 1801 s. The limit is the same before and after `toe`. A record of another satellite
/// that is nearer is ignored, and a satellite of another system gives `None`.
#[test]
fn glonass_select_limit_is_1800_seconds() {
    let time = week_time(300_000.0);
    for (offset, found) in [
        (-1800.0, true),
        (1800.0, true),
        (-1800.5, false),
        (1800.5, false),
        (-1801.0, false),
    ] {
        let toe = time + offset;
        let nav = {
            let mut nav = Navigation::new(Vec::new(), None);
            nav.insert_glonass(glonass_plain(5, 1, toe, toe));
            nav.insert_glonass(glonass_plain(6, 2, time, time));
            nav
        };
        assert_eq!(
            nav.select_glonass(glo(5), time).is_some(),
            found,
            "{offset}"
        );
        assert_eq!(nav.select_glonass(glo(6), time).unwrap().iode, 2);
    }
    let mut nav = Navigation::new(Vec::new(), None);
    nav.insert_glonass(glonass_plain(5, 1, time, time));
    assert!(nav.select_glonass(gps(5), time).is_none());
    assert!(nav.select_glonass(glo(7), time).is_none());
}

/// Source: RTKLIB-EX source, read: the nearest `toe` wins, and on a tie the later
/// record of the sorted list wins. The sort is by `tof`, so the later record is the
/// one with the larger `tof`, and the test gives the larger `tof` to each of the two
/// records in turn.
#[test]
fn glonass_select_picks_the_nearest_and_on_a_tie_the_later_record() {
    let time = week_time(300_000.0);
    let rec = |id, offset: f64, tof| glonass_plain(5, id, time + offset, week_time(tof));
    let mut nav = Navigation::new(Vec::new(), None);
    nav.insert_glonass(rec(1, -300.0, 10.0));
    nav.insert_glonass(rec(2, 200.0, 20.0));
    nav.insert_glonass(rec(3, -900.0, 30.0));
    assert_eq!(nav.select_glonass(glo(5), time).unwrap().iode, 2);
    for (tof_before, tof_after, expected) in [(10.0, 20.0, 2), (20.0, 10.0, 1)] {
        let mut nav = Navigation::new(Vec::new(), None);
        nav.insert_glonass(rec(1, -100.0, tof_before));
        nav.insert_glonass(rec(2, 100.0, tof_after));
        assert_eq!(nav.select_glonass(glo(5), time).unwrap().iode, expected);
    }
    // NaN time: no candidate
    assert!(nav.select_glonass(glo(5), time + f64::NAN).is_none());
}

/// Source: RTKLIB-EX source, read: a record with `|taun|` above 1 gives no clock, so
/// no state; `|taun|` = 1 gives a state. Both signs. The record that the GLONASS
/// selection rule picks is the one that is tested: a second record of the same
/// satellite with a good `taun` is farther away.
#[test]
fn glonass_clock_check_rejects_taun_above_one() {
    let time = week_time(300_000.0);
    for (taun, found) in [
        (1.0, true),
        (-1.0, true),
        (1.0 + 1e-12, false),
        (-1.0 - 1e-12, false),
        (0.5, true),
    ] {
        let mut near = glonass_plain(5, 1, time, week_time(10.0));
        near.taun = taun;
        let far = glonass_plain(5, 2, time + 1500.0, week_time(20.0));
        let mut nav = Navigation::new(Vec::new(), None);
        nav.insert_glonass(near);
        nav.insert_glonass(far);
        assert_eq!(
            nav.satellite_state(glo(5), time, 2.0e7).is_some(),
            found,
            "{taun}"
        );
    }
}

/// An SBAS record of the SBAS satellite `prn` with `af0` as its id.
fn sbas_plain(prn: u8, id: u8, t0: Time, tof: Time) -> SbasEphemeris {
    SbasEphemeris {
        satellite: Satellite::new(System::Sbas, prn).unwrap(),
        t0,
        tof,
        sva: 0,
        svh: 0,
        position: EcefPosition::from_raw([0.0; 3]),
        velocity: [0.0; 3],
        acceleration: [0.0; 3],
        af0: f64::from(id),
        af1: 0.0,
    }
}

fn sbas_ids(nav: &Navigation) -> Vec<f64> {
    nav.sbas_ephemerides().iter().map(|e| e.af0).collect()
}

/// Source: RTKLIB-EX source, read: the sort is by whole seconds of `tof`, then of
/// `t0`, then the satellite; a record with the satellite and the whole seconds of `t0`
/// of a record before it is a duplicate. Record 1 has the smaller `t0` and the larger
/// `tof` than record 2. Records 3 and 4 have an equal `tof` and `t0`. Record 7 has the
/// `tof` of records 3 and 4, a smaller `t0` and a larger satellite, so only `t0` puts
/// it before them. Record 5 is a duplicate of 3 (`t0` 0.5 s later) with a later `tof`;
/// record 6 is a duplicate of 2 with an earlier `tof`. Each order of the input and a
/// merge of two parts give the same list. Expected values by hand from the RTKLIB-EX
/// source.
#[test]
fn sbas_sort_and_duplicates_follow_cmpseph_and_uniqseph() {
    let records = [
        sbas_plain(129, 1, week_time(100.0), week_time(1000.0)),
        sbas_plain(129, 2, week_time(200.0), week_time(900.0)),
        sbas_plain(137, 3, week_time(300.0), week_time(1100.0)),
        sbas_plain(133, 4, week_time(300.0), week_time(1100.0)),
        sbas_plain(137, 5, week_time(300.5), week_time(1200.0)),
        sbas_plain(129, 6, week_time(200.0), week_time(800.0)),
        sbas_plain(158, 7, week_time(250.0), week_time(1100.0)),
    ];
    let by_insert = |records: &[SbasEphemeris]| {
        let mut nav = Navigation::new(Vec::new(), None);
        for record in records {
            nav.insert_sbas(record.clone());
        }
        nav
    };
    let expected = Vec::from([6.0, 1.0, 7.0, 4.0, 3.0]);
    assert_eq!(sbas_ids(&by_insert(&records)), expected);
    let mut reversed = records.clone();
    reversed.reverse();
    assert_eq!(sbas_ids(&by_insert(&reversed)), expected);
    let (first, second) = records.split_at(3);
    let mut joined = by_insert(first);
    joined.merge(by_insert(second));
    assert_eq!(sbas_ids(&joined), expected);
}

/// Source: RTKLIB-EX source, read: the sort is by whole seconds of `tof` first, then
/// `toe`, then the satellite. Record 1 has the smaller `toe` and the larger `tof` than
/// record 2, so the order by `toe` would be 1, 2 and the order of C is 2, 1. Among
/// equal `tof` the smaller `toe` comes first, and among equal `tof` and `toe` the
/// smaller satellite. The fractions are ignored.
#[test]
fn glonass_sort_is_by_tof_toe_and_satellite() {
    let mut nav = Navigation::new(Vec::new(), None);
    for record in [
        glonass_plain(5, 1, week_time(1000.0), week_time(300.0)),
        glonass_plain(5, 2, week_time(2000.0), week_time(100.0)),
        glonass_plain(7, 3, week_time(300.0), week_time(200.0)),
        glonass_plain(6, 4, week_time(400.0), week_time(200.0)),
        glonass_plain(2, 5, week_time(400.0), week_time(200.0)),
        glonass_plain(9, 6, week_time(800.0), week_time(400.1)),
        glonass_plain(8, 7, week_time(700.0), week_time(400.9)),
    ] {
        nav.insert_glonass(record);
    }
    assert_eq!(glonass_ids(&nav), vec![2, 3, 5, 4, 1, 7, 6]);
}

/// Known difference K9 for GLONASS, source: RTKLIB-EX source, read: C casts the
/// difference of the seconds of `tof` and of `toe` to `int`, which wraps for a
/// difference of 2^31 s or more, and sorts with a sort that is not stable. Records A
/// and B have a `tof` that is 4000 weeks apart (4000 * 604800 = 2_419_200_000 s); C
/// would cast the difference to -1_875_767_296 and sort B before A. This code sorts A
/// before B, for the input B, A. The same holds for two records with an equal `tof`
/// and a `toe` 4000 weeks apart. Records with equal sort keys and another `svh` keep
/// the order of the input. Expected values follow the rule of rtklib2 for known
/// difference K9 (see the documentation of `Navigation::insert_glonass`).
#[test]
fn glonass_k9_sort_is_stable_and_exact() {
    let far = Time::from_gps_week(1316 + 4000, 0.0).unwrap();
    assert!(far - week_time(0.0) > f64::from(i32::MAX));
    let toe = week_time(100.0);
    let a = glonass_plain(5, 1, toe, week_time(0.0));
    let mut b = glonass_plain(5, 2, toe, far);
    b.svh = 4; // another key, so that B is not a duplicate of A
    for order in [[b.clone(), a.clone()], [a.clone(), b.clone()]] {
        let mut nav = Navigation::new(Vec::new(), None);
        for eph in order {
            nav.insert_glonass(eph);
        }
        assert_eq!(glonass_ids(&nav), vec![1, 2]);
    }
    let c = glonass_plain(6, 3, week_time(0.0), week_time(50.0));
    let d = glonass_plain(6, 4, far, week_time(50.0));
    let mut nav = Navigation::new(Vec::new(), None);
    nav.insert_glonass(d);
    nav.insert_glonass(c);
    assert_eq!(glonass_ids(&nav), vec![3, 4]);

    // equal sort keys (the key does not hold `svh`): the order of the input stays
    let mut e = glonass_plain(7, 5, toe, week_time(60.0));
    e.svh = 4;
    let f = glonass_plain(7, 6, toe, week_time(60.0));
    let mut nav = Navigation::new(Vec::new(), None);
    nav.insert_glonass(e);
    nav.insert_glonass(f);
    assert_eq!(glonass_ids(&nav), vec![5, 6]);
}

/// A `GlonassEphemeris` that holds a satellite of another system is never used:
/// `glonass_channel` and `select_glonass` give `None` for it (RTKLIB-EX source, read:
/// it tests the system), and `satellite_state` of that satellite takes the Kepler list
/// only, with the group delay of the first Kepler record, not of the record in the
/// GLONASS list. A GLONASS satellite that has no such record gives no state.
#[test]
fn glonass_record_with_another_system_is_not_used() {
    let toe = week_time(100_000.0);
    let mut odd = glonass_plain(5, 1, toe, week_time(10.0));
    odd.satellite = gps(5);
    odd.dtaun = Some(9e-9);
    let mut nav = Navigation::new(Vec::new(), None);
    nav.insert_glonass(odd);
    assert_eq!(nav.glonass_ephemerides().len(), 1);
    assert_eq!(nav.glonass_channel(gps(5)), None);
    assert!(nav.select_glonass(gps(5), toe).is_none());
    assert!(nav.satellite_state(gps(5), toe, 2.0e7).is_none());
    assert!(nav.satellite_state(glo(5), toe, 2.0e7).is_none());
    let mut kepler = plain(5, 2, toe, week_time(10.0));
    kepler.group_delay = GroupDelay::Tgd(1e-8);
    nav.insert(kepler);
    let state = nav.satellite_state(gps(5), toe, 2.0e7).unwrap();
    assert_eq!(state.group_delay, GroupDelay::Tgd(1e-8));
    assert_eq!(nav.glonass_channel(gps(5)), None);
}

/// Known difference D11 (the C behaviour: RTKLIB-EX source, read): the duplicate key
/// of GLONASS records. The same satellite and `toe` with another `svh` are two
/// records, both kept in the order of `tof`; with an equal `svh` one is kept, the one
/// with the earlier `tof`, for both orders of the input. A `toe` that differs by a
/// whole second is another record; one that differs by a fraction only is the same.
/// Expected values follow the rule of rtklib2 for known difference D11 (see the
/// documentation of `Navigation::insert_glonass`).
#[test]
fn glonass_duplicates_follow_the_key_of_uniqgeph() {
    let toe = week_time(5000.0);
    let record = |id, toe: Time, tof: f64, svh| {
        let mut eph = glonass_plain(5, id, toe, week_time(tof));
        eph.svh = svh;
        eph
    };
    let a = record(1, toe, 10.0, 0);
    let b = record(2, toe, 20.0, 4);
    let c = record(3, toe, 30.0, 0);
    let d = record(4, toe + 1.0, 40.0, 0);
    let e = record(5, toe + 0.5, 50.0, 0);
    for order in [[&a, &b, &c, &d, &e], [&e, &d, &c, &b, &a]] {
        let mut nav = Navigation::new(Vec::new(), None);
        for eph in order {
            nav.insert_glonass(eph.clone());
        }
        // `c` and `e` have the key of `a` (same satellite, whole second of `toe`,
        // `svh`), so this code removes them (known difference D11). C keeps all 5
        // records: it compares each record only with the last kept record, and `b` or
        // `d` is between them. The expected list follows known difference D11, not the
        // C result.
        assert_eq!(glonass_ids(&nav), vec![1, 2, 4]);
    }
}

/// Known difference D11, source: RTKLIB-EX source, read: the records A (satellite 5,
/// `tof` 100), B (satellite 6, `tof` 100) and A2 (satellite 5, `tof` 101) sort as A,
/// B, A2. C compares A2 with the last kept record B and so keeps all three; this code
/// removes A2. `insert_glonass` of the earlier twin after the later one leaves the
/// earlier one. Expected values follow the rule of rtklib2 for known difference D11
/// (see the documentation of `Navigation::insert_glonass`).
#[test]
fn glonass_d11_removes_a_twin_that_is_not_next_to_its_pair() {
    let toe = week_time(5000.0);
    let a = glonass_plain(5, 1, toe, week_time(100.0));
    let b = glonass_plain(6, 2, toe, week_time(100.0));
    let a2 = glonass_plain(5, 3, toe, week_time(101.0));
    let mut nav = Navigation::new(Vec::new(), None);
    nav.insert_glonass(a2.clone());
    nav.insert_glonass(b.clone());
    assert_eq!(nav.glonass_ephemerides(), &[b.clone(), a2.clone()]);
    nav.insert_glonass(a.clone());
    assert_eq!(nav.glonass_ephemerides(), &[a.clone(), b.clone()]);
    nav.insert_glonass(a2);
    assert_eq!(nav.glonass_ephemerides(), &[a, b]);
}

/// Two GLONASS records with equal sort keys and equal duplicate keys but another
/// `gamn`: the one that is given first stays, for `insert_glonass` and for `merge`. The
/// rule is the stable sort of known difference K9 (see the documentation of
/// `Navigation::insert_glonass`); the sort of RTKLIB-EX is not stable, so there the record
/// that stays is not defined.
#[test]
fn glonass_equal_keys_keep_the_record_that_was_given_first() {
    let toe = week_time(5000.0);
    let first = glonass_plain(5, 1, toe, week_time(10.0));
    let mut second = first.clone();
    second.gamn = 1.0e-12;
    assert_ne!(first, second);
    for (a, b) in [(&first, &second), (&second, &first)] {
        let mut nav = Navigation::new(Vec::new(), None);
        nav.insert_glonass(a.clone());
        nav.insert_glonass(b.clone());
        assert_eq!(nav.glonass_ephemerides(), core::slice::from_ref(a));
        let mut one = Navigation::new(Vec::new(), None);
        one.insert_glonass(a.clone());
        let mut two = Navigation::new(Vec::new(), None);
        two.insert_glonass(b.clone());
        one.merge(two);
        assert_eq!(one.glonass_ephemerides(), core::slice::from_ref(a));
    }
}

/// For a mix of real records (the records of `GLONASS_CASES` and a Kepler record for
/// the other list) and made-up duplicates: chains of `insert_glonass` in the input
/// order, in the reverse order and in an interleaved order, and `merge` of two parts
/// in both directions give the same list, and this list is the one that the rules of
/// rtklib2 give by hand (the expected ids below): id 2 is a twin of id 1 with id 3 between
/// them and goes, known difference D11 (see the documentation of
/// `Navigation::insert_glonass`). `merge` keeps the Kepler records of both sides.
#[test]
fn glonass_insert_and_merge_give_one_list() {
    let toe = week_time(5000.0);
    let mut all: Vec<GlonassEphemeris> = Vec::new();
    for case in &GLONASS_CASES {
        all.extend(case.records.iter().map(|r| decode_glonass(r)));
    }
    // the records of the cases repeat; the duplicates are removed below
    assert_eq!(all.len(), 10);
    let mut late = all[0].clone();
    late.tof = late.tof + 5.0;
    all.push(late.clone());
    all.push(all[3].clone());
    all.push(glonass_plain(5, 1, toe, week_time(10.0)));
    all.push(glonass_plain(5, 2, toe, week_time(20.0)));
    all.push(glonass_plain(6, 3, toe, week_time(15.0)));
    let by_insert = |records: &[GlonassEphemeris]| {
        let mut nav = Navigation::new(Vec::new(), None);
        for record in records {
            nav.insert_glonass(record.clone());
        }
        nav
    };
    let expected = by_insert(&all);
    // R14, R15 and R17 have two records each, R05 and R06 one: 6 + 2 = 8. The first two
    // are the made-up records (a `tof` in the year 2005): ids 1 and 3, and not id 2.
    assert_eq!(expected.glonass_ephemerides().len(), 8);
    assert_eq!(glonass_ids(&expected)[..2], [1, 3]);
    assert!(
        expected
            .glonass_ephemerides()
            .iter()
            .all(|e| e.tof != late.tof)
    );
    let mut reversed = all.clone();
    reversed.reverse();
    let mut interleaved: Vec<GlonassEphemeris> = all.iter().step_by(2).cloned().collect();
    interleaved.extend(all.iter().skip(1).step_by(2).cloned());
    for order in [&reversed, &interleaved] {
        assert_eq!(
            by_insert(order).glonass_ephemerides(),
            expected.glonass_ephemerides()
        );
    }
    let (first, second) = all.split_at(all.len() / 2);
    let kepler = plain(5, 1, week_time(100.0), week_time(100.0));
    let other_kepler = plain(6, 2, week_time(200.0), week_time(200.0));
    let mut a = by_insert(first);
    a.insert(kepler.clone());
    let mut other = by_insert(second);
    other.insert(other_kepler.clone());
    a.merge(other);
    assert_eq!(a.glonass_ephemerides(), expected.glonass_ephemerides());
    assert_eq!(a.ephemerides(), &[kepler.clone(), other_kepler.clone()]);
    let mut b = by_insert(second);
    b.merge(by_insert(first));
    assert_eq!(b.glonass_ephemerides(), expected.glonass_ephemerides());
}

/// Source: RTKLIB-EX source, read: the group delay and the channel are the ones of the
/// first GLONASS record of the satellite in the order of the store (the earliest
/// `tof`), not of the record that the selection chose. R05 has two records: the
/// earlier `tof` with `dtaun` 1e-9 and channel 1, the later with 2e-9 and channel 2;
/// at the `toe` of the later one it is chosen, and the state has the values of the
/// earlier one. A record of R06 with an even earlier `tof` has other values and is not
/// taken. A record that is added later with an earlier `tof` becomes the first one.
#[test]
fn glonass_group_delay_and_channel_come_from_the_first_record() {
    let toe_a = week_time(100_000.0);
    let toe_b = week_time(101_800.0);
    let with = |mut eph: GlonassEphemeris, dtaun: Option<f64>, channel| {
        eph.dtaun = dtaun;
        eph.channel = channel;
        eph
    };
    let mut nav = Navigation::new(Vec::new(), None);
    nav.insert_glonass(with(
        glonass_plain(5, 2, toe_b, week_time(20.0)),
        Some(2e-9),
        2,
    ));
    nav.insert_glonass(with(
        glonass_plain(6, 3, toe_a, week_time(5.0)),
        Some(3e-9),
        3,
    ));
    nav.insert_glonass(with(
        glonass_plain(5, 1, toe_a, week_time(10.0)),
        Some(1e-9),
        1,
    ));
    assert_eq!(nav.glonass_ephemerides()[0].satellite, glo(6));
    assert_eq!(nav.select_glonass(glo(5), toe_b).unwrap().iode, 2);
    let state = nav.satellite_state(glo(5), toe_b, 2.0e7).unwrap();
    assert_eq!(state.group_delay, GroupDelay::Glonass { dtaun: Some(1e-9) });
    assert_eq!(nav.glonass_channel(glo(5)), Some(1));
    assert_eq!(nav.glonass_channel(glo(6)), Some(3));
    assert_eq!(nav.glonass_channel(glo(7)), None);
    assert_eq!(nav.glonass_channel(gps(5)), None);
    // the first record has no `dtaun`: the group delay is `None`, not the later value
    nav.insert_glonass(with(glonass_plain(5, 4, toe_a, week_time(1.0)), None, -4));
    let state = nav.satellite_state(glo(5), toe_b, 2.0e7).unwrap();
    assert_eq!(state.group_delay, GroupDelay::Glonass { dtaun: None });
    assert_eq!(nav.glonass_channel(glo(5)), Some(-4));
}

/// Source: RTKLIB-EX source, read; the orbit by the test transcription `c_orbit`. The
/// health of a GLONASS state is the `svh` of the selected record, with no rule applied
/// (the exclusion rule is part of the positioning, not of the container). The state
/// also has the velocity and clock drift of the 1 ms difference: `taun` and `gamn`
/// make the clock bias `-taun + gamn * t`, so the drift is `gamn`, and the velocity is
/// the 1 ms difference of the orbit of the test transcription `c_orbit`.
#[test]
fn glonass_state_has_health_clock_and_velocity() {
    let toe = week_time(100_000.0);
    let mut eph = glonass_plain(5, 1, toe, week_time(10.0));
    eph.svh = 4;
    eph.taun = 2e-4;
    eph.gamn = 3e-12;
    let nav = {
        let mut nav = Navigation::new(Vec::new(), None);
        nav.insert_glonass(eph.clone());
        nav
    };
    let time = toe + 10.0;
    let state = nav.satellite_state(glo(5), time, 0.0).unwrap();
    assert_eq!(state.health, 4);
    assert_eq!(state.variance, 25.0);
    // the transmission time is `time` moved by the clock: -taun + gamn * t
    let t = state.transmit_time - toe;
    assert!((state.clock_bias - (-2e-4 + 3e-12 * t)).abs() < 1e-18);
    assert!((state.clock_drift - 3e-12).abs() < 1e-15);
    // the velocity is the 1 ms difference of the orbit (`c_orbit`), to the last bit
    let now = c_orbit(&eph, state.transmit_time, 60.0);
    let next = c_orbit(&eph, state.transmit_time + 1e-3, 60.0);
    for ((got, a), b) in state.velocity.iter().zip(&now).zip(&next) {
        assert_eq!(*got, (b - a) / 1e-3);
    }
    assert_eq!(state.position.into_array(), now);
}

/// Source: the documented behaviour of this crate. Bad input: no panic and no endless
/// loop. A time far from `toe`, a NaN or infinite time, NaN fields, the position (0,
/// 0, 0) (the divide in the orbit derivative), an empty store, and a satellite of
/// another system. A far time gives a NaN position (known difference K17 of the
/// documentation of `rtklib2_core::ephemeris::GlonassEphemeris::position`: RTKLIB-EX would
/// integrate for a very long time).
#[test]
fn glonass_bad_input_does_not_panic() {
    let toe = week_time(100_000.0);
    let eph = glonass_plain(5, 1, toe, week_time(10.0));
    let far = eph.position(toe + 1.0e15);
    assert!(far.position.as_array().iter().all(|x| x.is_nan()));
    assert_eq!(far.variance, 25.0);
    // the last time that still has steps, in both directions
    assert!(
        eph.position(toe + 6.0e6)
            .position
            .as_array()
            .iter()
            .all(|x| x.is_finite())
    );
    assert!(
        eph.position(toe - 6.0e6)
            .position
            .as_array()
            .iter()
            .all(|x| x.is_finite())
    );
    assert!(
        eph.position(toe + 6.1e6)
            .position
            .as_array()
            .iter()
            .all(|x| x.is_nan())
    );
    for time in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let state = eph.position(toe + time);
        assert!(
            state.position.as_array().iter().all(|x| x.is_nan()),
            "{time}"
        );
        let _ = eph.clock_bias(toe + time);
    }
    let mut zero = eph.clone();
    zero.position = EcefPosition::from_raw([0.0; 3]);
    assert_eq!(zero.position(toe + 100.0).position.into_array(), [0.0; 3]);
    let mut broken = eph.clone();
    broken.position = EcefPosition::from_raw([f64::NAN; 3]);
    broken.taun = f64::NAN;
    broken.gamn = f64::INFINITY;
    let _ = broken.position(toe + 100.0);
    let _ = broken.clock_bias(toe + 100.0);
    let mut nav = Navigation::new(Vec::new(), None);
    assert!(nav.satellite_state(glo(5), toe, 2.0e7).is_none());
    assert!(nav.glonass_ephemerides().is_empty());
    // a Kepler record that holds a GLONASS satellite is never used
    nav.insert(with_satellite(plain(5, 1, toe, toe), "R05"));
    assert!(nav.satellite_state(glo(5), toe, 2.0e7).is_none());
    nav.insert_glonass(broken);
    // NaN `taun` does not fail the test `|taun| > 1`: a state with NaN values
    let state = nav.satellite_state(glo(5), toe, 2.0e7).unwrap();
    assert!(state.position.as_array().iter().all(|x| x.is_nan()));
    let state = nav.satellite_state(glo(5), toe, f64::NAN);
    assert!(
        state.is_none()
            || state
                .unwrap()
                .position
                .as_array()
                .iter()
                .all(|x| x.is_nan())
    );
    assert!(nav.satellite_state(gps(5), toe, 2.0e7).is_none());
    assert!(nav.select(glo(5), toe).is_none());
}

/// Source: RTKLIB-EX source, read: the largest time difference between `toe` and the time
/// for each system.
#[test]
fn max_toe_difference_is_the_c_table() {
    let table = [
        (System::Gps, 7200.0),
        (System::Glonass, 1800.0),
        (System::Galileo, 14400.0),
        (System::Qzss, 7200.0),
        (System::BeiDou, 21600.0),
        (System::Navic, 7200.0),
        (System::Sbas, 360.0),
    ];
    for (system, value) in table {
        assert_eq!(max_toe_difference(system), value);
    }
}
