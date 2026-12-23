use super::OptionNoteKind as Kind;
use super::table::{Kind as RowKind, TABLE};
use super::*;

fn read(text: &[u8]) -> (OptionSet, Vec<OptionNote>) {
    read_options(text).unwrap()
}

fn kinds(text: &[u8]) -> Vec<Kind> {
    read(text).1.into_iter().map(|note| note.kind).collect()
}

/// Text of the value of a key after a read of `text`.
fn value(text: &[u8], key: &str) -> String {
    read(text).0.get(key).unwrap().to_string()
}

fn read_as(key: &'static str, written: &str, used: &str) -> Kind {
    Kind::ValueReadAs {
        key,
        written: written.into(),
        used: used.into(),
    }
}

fn not_used(key: &'static str, value: &str) -> Kind {
    Kind::ValueNotUsed {
        key,
        value: value.into(),
    }
}

/// The key lines of a stored option file: the key and the text between `(` and the
/// last `)` of the comment.
fn key_lines(file: &str) -> Vec<(&str, Option<&str>)> {
    file.lines()
        .filter(|line| !line.starts_with('#') && line.contains('='))
        .map(|line| {
            let name = line.split('=').next().unwrap().trim_end();
            let comment = line
                .split_once(" # (")
                .map(|(_, rest)| rest.strip_suffix(')').unwrap());
            (name, comment)
        })
        .collect()
}

#[test]
fn table_holds_the_keys_of_the_kinds() {
    let count = |wanted: fn(&RowKind) -> bool| TABLE.iter().filter(|row| wanted(&row.kind)).count();
    assert_eq!(count(|kind| matches!(kind, RowKind::Choice(_))), 36);
    assert_eq!(count(|kind| matches!(kind, RowKind::Number(_))), 56);
    assert_eq!(count(|kind| matches!(kind, RowKind::Integer(_))), 13);
    assert_eq!(count(|kind| matches!(kind, RowKind::Text)), 23);
    for (index, row) in TABLE.iter().enumerate() {
        let first = TABLE.iter().position(|other| other.name.contains(row.name));
        assert_eq!(first, Some(index), "{}: found first", row.name);
        if let Some(OptionValue::Choice { name, .. }) = OptionSet::default().get(row.name) {
            assert!(!name.is_empty(), "{}: default word", row.name);
        }
    }
}

/// The written file holds the comment text of every key.
#[test]
fn table_order_and_comment_texts_are_those_of_the_stored_files() {
    let written = include_str!("../../../../testdata/options/lists_written.conf");
    let expected: Vec<_> = TABLE
        .iter()
        .map(|row| {
            let comment = (!row.comment.is_empty()).then_some(row.comment);
            (row.name, comment)
        })
        .collect();
    assert_eq!(key_lines(written), expected);
    // Older versions of RTKLIB wrote other words for these two keys.
    let older = ["pos1-tidecorr", "pos2-rejionno"];
    for file in [
        include_str!("../../../../testdata/options/f9p_ppk.conf"),
        include_str!("../../../../testdata/options/rtknavi_example.conf"),
    ] {
        let lines = key_lines(file);
        assert_eq!(lines.len(), 125);
        let mut rows = TABLE.iter();
        for (name, comment) in lines {
            let row = rows.find(|row| row.name == name).expect(name);
            if let Some(comment) = comment.filter(|_| !older.contains(&name)) {
                assert_eq!(comment, row.comment, "{name}");
            }
        }
    }
}

/// The defaults of an option file, typed by hand.
const DEFAULTS: &str = "\
pos1-posmode=kinematic pos1-frequency=l1+l2 pos1-soltype=forward pos1-elmask=15
pos1-snrmask_r=off pos1-snrmask_b=off pos1-snrmask_L1=0,0,0,0,0,0,0,0,0
pos1-snrmask_L2=0,0,0,0,0,0,0,0,0 pos1-snrmask_L5=0,0,0,0,0,0,0,0,0
pos1-snrmask_L6=0,0,0,0,0,0,0,0,0 pos1-dynamics=on pos1-tidecorr=0 pos1-ionoopt=brdc
pos1-tropopt=saas pos1-sateph=brdc pos1-posopt1=off pos1-posopt2=off pos1-posopt3=off
pos1-posopt4=off pos1-posopt5=off pos1-posopt6=off pos1-exclsats= pos1-navsys=45
pos2-armode=fix-and-hold pos2-gloarmode=fix-and-hold pos2-bdsarmode=off
pos2-arfilter=on pos2-arthres=3 pos2-arthresmin=3 pos2-arthresmax=3 pos2-arthres1=0.25
pos2-arthres2=0 pos2-arthres3=1e-09 pos2-arthres4=1e-05 pos2-varholdamb=0.1
pos2-gainholdamb=0.01 pos2-arlockcnt=0 pos2-minfixsats=4 pos2-minholdsats=5
pos2-mindropsats=10 pos2-arelmask=0 pos2-arminfix=20 pos2-armaxiter=1
pos2-elmaskhold=0 pos2-aroutcnt=20 pos2-maxage=30 pos2-syncsol=off
pos2-slipthres=0.05 pos2-dopthres=0 pos2-rejionno=5 pos2-rejphase=5 pos2-rejcode=30
pos2-niter=1 pos2-baselen=0 pos2-basesig=0 out-solformat=llh out-outhead=on
out-outopt=off out-outvel=off out-timesys=gpst out-timeform=hms out-timendec=3
out-degform=deg out-fieldsep= out-outsingle=off out-maxsolstd=0 out-height=ellipsoidal
out-geoid=internal out-solstatic=all out-nmeaintv1=0 out-nmeaintv2=0 out-outstat=off
stats-eratio1=300 stats-eratio2=300 stats-eratio5=300 stats-eratio6=300
stats-errphase=0.003 stats-errphaseel=0.003 stats-errphasebl=0 stats-errdoppler=1
stats-snrmax=52 stats-errsnr=0 stats-errrcv=0 stats-stdbias=30 stats-stdiono=0.03
stats-stdtrop=0.3 stats-prnaccelh=0.1 stats-prnaccelv=0.01 stats-prnbias=0.0001
stats-prniono=0.001 stats-prntrop=0.0001 stats-prnpos=0 stats-clkstab=5e-12
ant1-postype=llh ant1-pos1=0 ant1-pos2=0 ant1-pos3=0 ant1-anttype= ant1-antdele=0
ant1-antdeln=0 ant1-antdelu=0 ant2-postype=llh ant2-pos1=0 ant2-pos2=0 ant2-pos3=0
ant2-anttype= ant2-antdele=0 ant2-antdeln=0 ant2-antdelu=0 ant2-maxaveep=1
ant2-initrst=on misc-timeinterp=off misc-sbasatsel=0 misc-rnxopt1= misc-rnxopt2=
misc-pppopt= file-satantfile= file-rcvantfile= file-staposfile= file-geoidfile=
file-ionofile= file-dcbfile= file-eopfile= file-blqfile= file-tempdir=
file-geexefile= file-solstatfile= file-tracefile=";

#[test]
fn defaults_are_those_of_an_option_file() {
    let set = OptionSet::default();
    let typed: Vec<String> = DEFAULTS.split_whitespace().map(str::to_owned).collect();
    let stored: Vec<String> = set
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    assert_eq!(stored, typed);
    assert_eq!(read(b""), (set, Vec::new()));
}
