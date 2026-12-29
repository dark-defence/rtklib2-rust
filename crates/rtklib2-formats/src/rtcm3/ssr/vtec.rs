// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The message of the vertical total electron content (VTEC): 1264.

use super::{
    Fields, INTERVAL_BITS, ISSUE_BITS, PROVIDER_BITS, SOLUTION_BITS, SsrMessage, UPDATE_INTERVALS,
    WEEK_EPOCH_BITS,
};
use crate::Error;
use crate::rtcm3::decoder::{Rtcm3Decoder, Rtcm3Output};
use crate::rtcm3::frame::length_error;
use alloc::vec::Vec;
use rtklib2_core::corrections::{IonosphereCorrection, IonosphereLayer, Validity};

/// The message number.
pub(super) const TYPE_1264: u16 = 1264;

/// Widths of the quality value and of the layer count, and the step of the value (TECU).
const QUALITY_BITS: usize = 9;
const LAYER_COUNT_BITS: usize = 2;
const QUALITY_STEP: f64 = 0.05;
/// Widths of the height, the degree and the order of a layer, and the step of the height
/// (m).
const HEIGHT_BITS: usize = 8;
const DEGREE_BITS: usize = 4;
const HEIGHT_STEP: f64 = 10_000.0;
/// Width of a coefficient, and the number of steps of 1 TECU.
const COEFFICIENT_BITS: usize = 16;
const COEFFICIENT_STEPS: f64 = 200.0;

/// The head of a layer: height (m), degree and order.
fn layer_head(fields: &mut Fields<'_>) -> Result<(f64, u8, u8), Error> {
    let height = f64::from(fields.unsigned(HEIGHT_BITS)?) * HEIGHT_STEP;
    let degree = fields.unsigned(DEGREE_BITS)? as u8 + 1;
    let order = fields.unsigned(DEGREE_BITS)? as u8 + 1;
    Ok((height, degree, order))
}

/// Number of coefficients of a layer: the cosine ones of the orders 0 to `order`, then
/// the sine ones of the orders 1 to `order`. An order above the degree has none.
fn coefficient_count(degree: u8, order: u8) -> usize {
    let degrees = |from: u8| (from..=order).map(|k| usize::from((degree + 1).saturating_sub(k)));
    degrees(0).chain(degrees(1)).sum()
}

/// Checks that all layers are in the frame.
fn check_length(mut fields: Fields<'_>, layers: u32) -> Result<(), Error> {
    for _ in 0..layers {
        let (_, degree, order) = layer_head(&mut fields)?;
        let len = coefficient_count(degree, order) * COEFFICIENT_BITS;
        if !fields.has(len) {
            return Err(length_error(fields.number));
        }
        fields.pos += len;
    }
    Ok(())
}

/// Reads one layer.
fn layer(fields: &mut Fields<'_>) -> Result<IonosphereLayer, Error> {
    let (height, degree, order) = layer_head(fields)?;
    let mut layer = IonosphereLayer::new(height, degree, order);
    for (table, first) in [(&mut layer.cosine, 0), (&mut layer.sine, 1)] {
        for k in first..=usize::from(order) {
            for row in table.iter_mut().take(usize::from(degree) + 1).skip(k) {
                let value = fields.signed(COEFFICIENT_BITS)?;
                if let Some(place) = row.get_mut(k) {
                    *place = f64::from(value) / COEFFICIENT_STEPS;
                }
            }
        }
    }
    Ok(layer)
}

impl Rtcm3Decoder {
    /// Decodes a VTEC message. A message that is too short is refused and leaves the time
    /// unchanged.
    pub(super) fn decode_vtec(
        &mut self,
        mut fields: Fields<'_>,
        igs_subtype: Option<u8>,
    ) -> Result<Rtcm3Output, Error> {
        let number = fields.number;
        let head = WEEK_EPOCH_BITS
            + INTERVAL_BITS
            + 1
            + ISSUE_BITS
            + PROVIDER_BITS
            + SOLUTION_BITS
            + QUALITY_BITS
            + LAYER_COUNT_BITS;
        if !fields.has(head) {
            return Err(length_error(number));
        }
        let tow = fields.unsigned(WEEK_EPOCH_BITS)?;
        let interval = UPDATE_INTERVALS[fields.unsigned(INTERVAL_BITS)? as usize];
        let more_follows = fields.unsigned(1)? == 1;
        let issue = fields.unsigned(ISSUE_BITS)? as u8;
        let provider = fields.unsigned(PROVIDER_BITS)? as u16;
        let solution = fields.unsigned(SOLUTION_BITS)? as u8;
        let quality = f64::from(fields.unsigned(QUALITY_BITS)?) * QUALITY_STEP;
        let count = fields.unsigned(LAYER_COUNT_BITS)? + 1;
        check_length(fields, count)?;
        let time = self.adjweek(f64::from(tow), number)?;
        let layers = (0..count)
            .map(|_| layer(&mut fields))
            .collect::<Result<Vec<_>, _>>()?;
        let validity = Validity::new(time, interval, issue);
        Ok(Rtcm3Output::Corrections(SsrMessage {
            number,
            igs_subtype,
            time,
            more_follows,
            provider,
            solution,
            parts: Vec::new(),
            ionosphere: Some(IonosphereCorrection::new(validity, quality, layers)),
            data: true,
        }))
    }
}
