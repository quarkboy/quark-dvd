//! Convert chapter marks expressed as coded-picture numbers or source timecode.
use quark_json::JsonWriter;

fn frame_number(text: &str, fps: u64) -> Result<(u64, bool), String> {
    if !text.contains([':', ';']) {
        return text
            .parse()
            .map(|n| (n, false))
            .map_err(|_| "expected a frame number or HH:MM:SS:FF".into());
    }
    let drop = text.contains(';');
    let terms: Vec<_> = text.split([':', ';']).collect();
    if terms.len() != 4
        || (drop
            && (text.matches(';').count() != 1
                || text.rsplit_once(';').is_none_or(|(_, f)| f != terms[3])))
    {
        return Err("expected HH:MM:SS:FF or HH:MM:SS;FF".into());
    }
    let [h, m, s, f]: [u64; 4] = terms
        .iter()
        .map(|p| p.parse::<u64>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "invalid timecode field")?
        .try_into()
        .map_err(|_| "invalid timecode")?;
    if m >= 60 || s >= 60 || f >= fps {
        return Err(format!("timecode field outside the range for {fps} fps"));
    }
    if drop && (fps != 30 || (m % 10 != 0 && s == 0 && f < 2)) {
        return Err("invalid drop-frame label for this video".into());
    }
    let minutes = h
        .checked_mul(60)
        .and_then(|v| v.checked_add(m))
        .ok_or("timecode is too large")?;
    let frame = minutes
        .checked_mul(60)
        .and_then(|v| v.checked_add(s))
        .and_then(|v| v.checked_mul(fps))
        .and_then(|v| v.checked_add(f))
        .ok_or("timecode is too large")?;
    Ok((
        if drop {
            frame - 2 * (minutes - minutes / 10)
        } else {
            frame
        },
        drop,
    ))
}

fn timecode(frame: u64, fps: u64, drop: bool) -> String {
    let (nominal, separator) = if drop {
        let ten_minutes = frame / 17_982;
        let remaining = (frame % 17_982).saturating_sub(2);
        (frame + 18 * ten_minutes + 2 * (remaining / 1_798), ';')
    } else {
        (frame, ':')
    };
    let seconds = nominal / fps;
    format!(
        "{:02}:{:02}:{:02}{separator}{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
        nominal % fps
    )
}

pub(crate) fn report(
    starts: &[(u64, bool)],
    frames: u64,
    rate_code: u8,
    input: &str,
) -> Result<String, String> {
    let (fps, standard) = match rate_code {
        1 => (24, "Ntsc"),
        3 => (25, "Pal"),
        4 => (30, "Ntsc"),
        _ => return Err("Could not identify a supported DVD MPEG-2 frame rate.".into()),
    };
    if frames == 0 || starts.is_empty() {
        return Err("The video contains no chapter frames.".into());
    }
    let mut rows = Vec::new();
    for (i, line) in input.lines().enumerate() {
        let text = line
            .split("//")
            .next()
            .unwrap_or_default()
            .split('#')
            .next()
            .unwrap_or_default()
            .trim();
        if text.is_empty() {
            continue;
        }
        let line = i + 1;
        let (frame, drop) =
            frame_number(text, fps).map_err(|msg| format!("Line {line}: {msg}."))?;
        if frame >= frames {
            return Err(format!(
                "Line {line}: frame {frame} is outside the video (last frame {}).",
                frames - 1
            ));
        }
        let next = starts.partition_point(|(n, _)| *n < frame);
        let previous = next.saturating_sub(1);
        let gop = if next < starts.len()
            && frame.abs_diff(starts[next].0) < frame.abs_diff(starts[previous].0)
        {
            next
        } else {
            previous
        };
        if let Some(&(last, _, last_gop)) = rows.last() {
            if frame <= last {
                return Err(format!("Line {line}: chapter marks must increase."));
            }
            if gop == last_gop {
                return Err(format!("Line {line}: two chapter marks land on GOP {gop}."));
            }
        }
        rows.push((frame, drop, gop));
    }
    if rows.is_empty() {
        return Err("Enter at least one chapter mark.".into());
    }
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("standard", standard);
        o.field("totalGops", starts.len());
        o.field("totalFrames", frames);
        o.field_array("chapters", |a| {
            for (idx, &(frame, drop, gop)) in rows.iter().enumerate() {
                let (snapped, closed) = starts[gop];
                a.elem_object(|r| {
                    r.field("index", idx + 1);
                    r.field("requestedFrame", frame);
                    r.field("requestedTc", timecode(frame, fps, drop).as_str());
                    r.field("gopIndex", gop);
                    r.field("iframeNumber", snapped);
                    r.field("snappedTc", timecode(snapped, fps, drop).as_str());
                    r.field("deltaFrames", snapped.cast_signed() - frame.cast_signed());
                    r.field("closedGop", closed);
                });
            }
        });
    });
    Ok(w.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_frame_labels_and_film_source_rate() {
        for (frame, label) in [
            (1799, "00:00:59;29"),
            (1800, "00:01:00;02"),
            (17_982, "00:10:00;00"),
            (107_892, "01:00:00;00"),
        ] {
            assert_eq!(frame_number(label, 30).unwrap(), (frame, true));
            assert_eq!(timecode(frame, 30, true), label);
        }
        assert!(frame_number("00:01:00;00", 30).is_err());
        assert!(frame_number("00:01:00;02", 24).is_err());
        assert_eq!(frame_number("00:01:00:00", 24).unwrap().0, 1440);
    }

    #[test]
    fn invalid_marks_never_replace_chapters_with_a_default() {
        let starts = [(0, true), (12, false), (24, true)];
        for input in [
            "",
            "# only",
            "oops",
            "0\n999",
            "24\n12",
            "1\n2",
            "00:63:00:00",
            "00:00:00:30",
            "00;00:00:20",
            "18446744073709551615:00:00:00",
        ] {
            assert!(report(&starts, 36, 4, input).is_err(), "{input}");
        }
        assert!(
            report(&starts, 36, 4, "# chapters\n6 // tie -> earlier\n8")
                .unwrap()
                .contains("\"gopIndex\":1")
        );
    }
}
