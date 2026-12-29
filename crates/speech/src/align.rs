//! When every token was said: dynamic time warping through where the decoder looked in the sound,
//! over the attention heads known to follow it.

/// The start and end of each of `count` tokens in steps of 20 ms. `looked` has a matrix for every
/// head, tokens × steps after softmax, whose row `first` belongs to the first token; the row after
/// the last token must be there too.
pub fn times(looked: &[Vec<Vec<f32>>], first: usize, count: usize) -> Vec<(usize, usize)> {
    let rows = count + 1;
    let steps = looked.first().and_then(|h| h.first()).map_or(0, Vec::len);
    if steps == 0 || looked.iter().any(|h| h.len() < first + rows) {
        return vec![(0, 0); count];
    }
    let mut cost = vec![0f32; rows * steps];
    for head in looked {
        let n = head.len() as f32;
        // against the other tokens at the same moment
        let mut even = vec![vec![0f32; steps]; rows];
        for j in 0..steps {
            let mean = head.iter().map(|row| row[j]).sum::<f32>() / n;
            let spread = (head.iter().map(|row| (row[j] - mean).powi(2)).sum::<f32>() / n).sqrt().max(1e-8);
            for (r, row) in even.iter_mut().enumerate() {
                row[j] = (head[first + r][j] - mean) / spread;
            }
        }
        for (r, row) in even.iter().enumerate() {
            for (j, v) in median7(row).into_iter().enumerate() {
                cost[r * steps + j] -= v / looked.len() as f32;
            }
        }
    }
    let starts = path_starts(&cost, rows, steps);
    (0..count).map(|i| (starts[i], starts[i + 1].max(starts[i]))).collect()
}

fn median7(x: &[f32]) -> Vec<f32> {
    let last = x.len() as isize - 1;
    let at = |i: isize| {
        x[if i < 0 {
            (-i).min(last)
        } else if i > last {
            (2 * last - i).max(0)
        } else {
            i
        } as usize]
    };
    (0..x.len() as isize)
        .map(|i| {
            let mut near = [0f32; 7];
            for (k, v) in near.iter_mut().enumerate() {
                *v = at(i + k as isize - 3);
            }
            near.sort_by(f32::total_cmp);
            near[3]
        })
        .collect()
}

/// The step at which the cheapest way through `cost` reaches every row.
fn path_starts(cost: &[f32], rows: usize, steps: usize) -> Vec<usize> {
    let width = steps + 1;
    let mut sum = vec![f32::INFINITY; (rows + 1) * width];
    let mut from = vec![0u8; (rows + 1) * width];
    sum[0] = 0.0;
    for i in 1..=rows {
        for j in 1..=steps {
            let (both, down, right) = (sum[(i - 1) * width + j - 1], sum[(i - 1) * width + j], sum[i * width + j - 1]);
            let (best, way) = if both <= down && both <= right {
                (both, 0)
            } else if down <= right {
                (down, 1)
            } else {
                (right, 2)
            };
            sum[i * width + j] = cost[(i - 1) * steps + j - 1] + best;
            from[i * width + j] = way;
        }
    }
    let mut starts = vec![0; rows];
    let (mut i, mut j) = (rows, steps);
    while i > 0 && j > 0 {
        starts[i - 1] = j - 1;
        match from[i * width + j] {
            0 => {
                i -= 1;
                j -= 1;
            }
            1 => i -= 1,
            _ => j -= 1,
        }
    }
    starts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_start_where_the_decoder_looks() {
        // a prompt of one row, three tokens looking at 0..10, 10..25 and 25..40, then the end
        let bands = [(0, 1), (0, 10), (10, 25), (25, 40), (40, 50)];
        let head: Vec<Vec<f32>> = bands.iter().map(|(a, b)| (0..50).map(|j| if (*a..*b).contains(&j) { 1.0 } else { 0.0 }).collect()).collect();
        let got = times(&[head.clone(), head], 1, 3);
        for (got, want) in got.iter().zip([(0, 10), (10, 25), (25, 40)]) {
            assert!(got.0.abs_diff(want.0) <= 1 && got.1.abs_diff(want.1) <= 1, "{got:?} is not {want:?}");
        }
        assert_eq!(times(&[], 0, 2), vec![(0, 0); 2]);
    }

    #[test]
    fn a_short_row_is_filtered() {
        assert_eq!(median7(&[1.0]), vec![1.0]);
        assert_eq!(median7(&[0.0, 0.0, 0.0, 9.0, 0.0, 0.0, 0.0]), vec![0.0; 7]);
    }
}
