/// Formats a byte count into a clean human-readable string matching Windows Task Manager.
pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    const TIB: f64 = GIB * 1024.0;

    let b = bytes as f64;
    if b >= TIB {
        format!("{:.1} TiB", b / TIB)
    } else if b >= GIB {
        format!("{:.1} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.0} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Renders an aligned ASCII table with a header separator.
pub fn print_table(headers: &[&str], rows: &[Vec<String>]) {
    let mut widths: Vec<usize> = headers.iter().map(|h| h.len()).collect();
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if i < widths.len() {
                widths[i] = widths[i].max(cell.len());
            }
        }
    }

    let format_row = |cells: &[String]| -> String {
        cells
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{:<width$}", c, width = widths[i]))
            .collect::<Vec<_>>()
            .join("  ")
    };

    let header_cells: Vec<String> = headers.iter().map(|h| (*h).to_string()).collect();
    println!("{}", format_row(&header_cells));

    let sep: Vec<String> = widths.iter().map(|w| "-".repeat(*w)).collect();
    println!("{}", sep.join("  "));

    for row in rows {
        println!("{}", format_row(row));
    }
}

/// Formats a WDDM numeric driver version (e.g. `2400` -> `"WDDM 2.4"`).
pub fn format_wddm_version(ver: u32) -> String {
    match ver {
        1000 => "WDDM 1.0".to_string(),
        1100 => "WDDM 1.1".to_string(),
        1200 => "WDDM 1.2".to_string(),
        1300 => "WDDM 1.3".to_string(),
        v if v >= 2000 => {
            let major = v / 1000;
            let minor = (v % 1000) / 100;
            format!("WDDM {major}.{minor}")
        }
        0 => "Unknown".to_string(),
        other => format!("WDDM ({other})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes_and_wddm_versions() {
        assert_eq!(format_bytes(8 * 1024 * 1024 * 1024), "8.0 GiB");
        assert_eq!(format_bytes(512 * 1024 * 1024), "512 MiB");
        assert_eq!(format_wddm_version(2400), "WDDM 2.4");
        assert_eq!(format_wddm_version(3200), "WDDM 3.2");
    }
}
