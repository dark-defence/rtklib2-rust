//! The tab Satellites, ratio: the number of satellites, the age of the differential data
//! and the ratio of the fix of each shown file over time.

use eframe::egui;

use super::pointer::{self, Pointed, Sign};
use super::time_plot::{self, Spec};
use super::{
    Axis, Drawing, Part, PlotFile, PlotsView, Y_MARGIN, column_count, draw, layout, marker, marks,
    tabs, y_range,
};
use crate::panels::number_text;
use crate::series::columns;
use crate::solution_file::Values;

const NO_COLUMN_TEXT: &str = "The files have no such column.";

/// The plots: the label, the decimals of a value, the value of a point and whether the
/// axis holds whole numbers only and starts at 0.
struct Kind {
    label: &'static str,
    decimals: usize,
    of: fn(&Values) -> f32,
    whole: bool,
    from_zero: bool,
}

const KINDS: [Kind; 3] = [
    Kind {
        label: "Satellites",
        decimals: 0,
        of: |values| values.satellites,
        whole: true,
        from_zero: false,
    },
    Kind {
        label: "Age (s)",
        decimals: 2,
        of: |values| values.age_s,
        whole: false,
        from_zero: false,
    },
    Kind {
        label: "Ratio",
        decimals: 1,
        of: |values| values.ratio,
        whole: false,
        from_zero: true,
    },
];

/// What the lines were made for.
#[derive(PartialEq)]
struct Key {
    numbers: Vec<u64>,
    range: [f64; 2],
    width: usize,
}

#[derive(Default)]
pub(super) struct ValuesTab {
    /// The values of each file in the order of [`KINDS`], NaN where it has none.
    series: Vec<(u64, [Vec<f64>; KINDS.len()])>,
    drawn: Option<(Key, Vec<[Drawing; KINDS.len()]>)>,
}

impl ValuesTab {
    pub(super) fn clear(&mut self) {
        self.series.clear();
        self.drawn = None;
    }

    /// The values of the file `number`, for the tests and the cursor.
    pub(super) fn series(&self, number: u64) -> Option<&[Vec<f64>; KINDS.len()]> {
        let found = self.series.iter().find(|(of, _)| *of == number);
        found.map(|(_, series)| series)
    }

    /// Makes the lines of the files for `range`, when they are not the kept ones.
    fn prepare(&mut self, files: &[PlotFile<'_>], (axis, range): (Axis, [f64; 2]), width: f32) {
        for plotted in files {
            let number = plotted.file.number();
            if self.series(number).is_none() {
                let values = &plotted.file.file().values;
                let series = std::array::from_fn(|kind| {
                    values
                        .iter()
                        .map(|v| f64::from((KINDS[kind].of)(v)))
                        .collect()
                });
                self.series.push((number, series));
            }
        }
        let key = Key {
            numbers: files.iter().map(|f| f.file.number()).collect(),
            range,
            width: width as usize,
        };
        if self.drawn.as_ref().is_some_and(|(of, _)| *of == key) {
            return;
        }
        // A file that is shown no more leaves no values behind.
        self.series.retain(|(of, _)| key.numbers.contains(of));
        let count = column_count(width, files.len(), 1);
        let drawn = files
            .iter()
            .map(|plotted| {
                let series = plotted.file.series();
                let shift = series.midnight - axis.origin;
                let own = range.map(|t| t - shift);
                let Some(values) = self.series(plotted.file.number()) else {
                    return Default::default();
                };
                std::array::from_fn(|kind| {
                    let mut pieces =
                        columns(&series.times, &values[kind], own, count, &series.gaps);
                    for point in pieces.iter_mut().flatten() {
                        point.x += shift;
                    }
                    Drawing {
                        marks: marks(&pieces, range, count),
                        pieces,
                        ..Default::default()
                    }
                })
            })
            .collect();
        self.drawn = Some((key, drawn));
    }
}

impl PlotsView {
    pub(super) fn values_tab(
        &mut self,
        ui: &mut egui::Ui,
        files: &[PlotFile<'_>],
        (axis, range): (Axis, [f64; 2]),
    ) {
        ui.horizontal_wrapped(|ui| tabs(ui, &mut self.tab));
        let pointed = self.pointed(files);
        let below = pointed.is_some();
        layout(ui, (false, below, 0), &mut |ui, part| match part {
            Part::Plots(height) => {
                self.values
                    .prepare(files, (axis, range), ui.available_width());
                for index in 0..KINDS.len() {
                    self.values_plot(ui, files, index, (axis, range, height), pointed.as_ref());
                }
            }
            Part::Below => {
                if let Some(pointed) = &pointed {
                    self.pointed_text(ui, files, pointed);
                }
            }
            Part::Side => (),
        });
    }

    fn values_plot(
        &mut self,
        ui: &mut egui::Ui,
        files: &[PlotFile<'_>],
        index: usize,
        (axis, range, height): (Axis, [f64; 2], f32),
        pointed: Option<&Pointed>,
    ) {
        let kind = &KINDS[index];
        let Some((_, drawn)) = &self.values.drawn else {
            return;
        };
        let missing = files.iter().all(|f| {
            let series = self.values.series(f.file.number());
            series.is_none_or(|series| series[index].iter().all(|v| v.is_nan()))
        });
        // The file, its time on the axis and its value at the cursor.
        let at: Vec<(usize, f64, f64)> = pointed.map_or_else(Vec::new, |pointed| {
            let places = pointed.epochs.iter().zip(files).enumerate();
            places
                .filter_map(|(file, (epoch, plotted))| {
                    let series = plotted.file.series();
                    let values = self.values.series(plotted.file.number())?;
                    let i = (*epoch)?;
                    let time = series.midnight - axis.origin + series.times[i];
                    Some((file, time, values[index][i])).filter(|at| at.2.is_finite())
                })
                .collect()
        });
        let mut y = y_range(drawn.iter().map(|drawings| &drawings[index]), range);
        if kind.from_zero {
            let top = y.map_or(0.0, |[_, high]| high);
            y = Some([
                0.0,
                if top > 0.0 {
                    top * (1.0 + Y_MARGIN)
                } else {
                    1.0
                },
            ]);
        }
        let spec = Spec {
            id: ("values_plot", index),
            label: kind.label,
            height,
            lowest: index + 1 == KINDS.len(),
            axis,
            range,
            y,
            whole: kind.whole,
            cursor: pointed.map(|pointed| pointed.time - axis.origin),
        };
        let shown = time_plot::show(ui, &spec, |plot_ui| {
            // The first file of the list lies on top, as on the map.
            for (plotted, drawings) in files.iter().zip(drawn).rev() {
                draw(plot_ui, plotted, &drawings[index], false);
            }
            for &(file, time, value) in at.iter().rev() {
                let plotted = &files[file];
                pointer::point(plot_ui, marker(plotted.mark), [time, value], plotted.color);
            }
        });
        if missing {
            let font = egui::TextStyle::Body.resolve(ui.style());
            let color = ui.visuals().text_color();
            let painter = ui.painter_at(shown.frame);
            let middle = shown.frame.center();
            painter.text(
                middle,
                egui::Align2::CENTER_CENTER,
                NO_COLUMN_TEXT,
                font,
                color,
            );
        }
        let texts: Vec<(Sign, String)> = at
            .iter()
            .map(|&(file, _, value)| {
                let sign = Sign::File(files[file].mark, files[file].color);
                (sign, number_text(value, kind.decimals))
            })
            .collect();
        pointer::values(ui, shown.frame, &texts);
        self.take(ui.ctx(), &shown, files);
    }
}
