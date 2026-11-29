//! Measures the six full-screen images from `scripts/parity/first-screen.mjs`.
//! Passing this necessary check does not certify layout, colors or masked SSIM.

use std::path::Path;
use std::process::ExitCode;

use serde_json::{Map, Value};
use tterm_parity::compare::FULL_SSIM_MIN;
use tterm_parity::compare::image_diff::{heatmap, ssim};

#[derive(Clone, Copy)]
struct PhysicalViewport {
    width: u32,
    height: u32,
}

fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let root = tterm_parity::repo_root().join("target/parity/first-screen");
    let physical = validate_capture(&root.join("capture.json"))?;
    let mut passed = true;
    for theme in ["dark", "light"] {
        for screen in [
            "workspace.first-screen",
            "profiles.list.first-screen",
            "settings.terminal.font",
        ] {
            let file = format!("{screen}.png");
            let reference =
                image::open(root.join("reference").join(theme).join(&file))?.into_rgba8();
            let actual = image::open(root.join("gpui").join(theme).join(&file))?.into_rgba8();
            let (reference_width, reference_height) = reference.dimensions();
            let (actual_width, actual_height) = actual.dimensions();
            if (reference_width, reference_height) != (physical.width, physical.height) {
                return Err(format!(
                    "{theme}/{file}: reference dimensions {reference_width}x{reference_height} do not match capture physical viewport {}x{}",
                    physical.width, physical.height
                )
                .into());
            }
            if (actual_width, actual_height) != (physical.width, physical.height) {
                return Err(format!(
                    "{theme}/{file}: actual dimensions {actual_width}x{actual_height} do not match capture physical viewport {}x{}",
                    physical.width, physical.height
                )
                .into());
            }
            let score = ssim(&reference, &actual, None);
            println!("{theme} {screen} {score:.6}");
            if score < FULL_SSIM_MIN {
                let output = root.join("heatmaps").join(theme);
                std::fs::create_dir_all(&output)?;
                heatmap(&reference, &actual).save(output.join(&file))?;
                passed = false;
            }
        }
    }
    Ok(if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn validate_capture(path: &Path) -> Result<PhysicalViewport, String> {
    let source = std::fs::read_to_string(path)
        .map_err(|error| format!("{}: failed to read capture.json: {error}", path.display()))?;
    let value: Value = serde_json::from_str(&source)
        .map_err(|error| format!("{}: invalid capture.json: {error}", path.display()))?;
    let capture = value
        .as_object()
        .ok_or_else(|| format!("{}: capture.json must be a JSON object", path.display()))?;

    let platform = capture
        .get("platform")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{}: platform must be a string", path.display()))?;

    let (logical, dpr, physical): ((u32, u32), f64, (u32, u32)) = match platform {
        "windows" => ((800, 600), 1.0, (800, 600)),
        "macos" => ((800, 600), 2.0, (1600, 1200)),
        other => {
            return Err(format!(
                "{}: unsupported platform {other:?}",
                path.display()
            ));
        }
    };

    let logical_viewport = required_object(capture, path, "logicalViewport")?;
    let actual_logical = dimensions(logical_viewport, path, "logicalViewport")?;
    if actual_logical != logical {
        return Err(format!(
            "{}: logicalViewport must be {}x{}, got {}x{}",
            path.display(),
            logical.0,
            logical.1,
            actual_logical.0,
            actual_logical.1
        ));
    }

    let reference_dpr = required_number(capture, path, "referenceDpr", "referenceDpr")?;
    if reference_dpr != dpr {
        return Err(format!(
            "{}: referenceDpr must be {dpr}, got {reference_dpr}",
            path.display()
        ));
    }

    let physical_viewport = required_object(capture, path, "physicalViewport")?;
    let actual_physical = dimensions(physical_viewport, path, "physicalViewport")?;
    if actual_physical != physical {
        return Err(format!(
            "{}: physicalViewport must be {}x{}, got {}x{}",
            path.display(),
            physical.0,
            physical.1,
            actual_physical.0,
            actual_physical.1
        ));
    }

    let viewport = required_object(capture, path, "viewport")?;
    let actual_viewport = dimensions(viewport, path, "viewport")?;
    if actual_viewport != logical {
        return Err(format!(
            "{}: viewport must be {}x{}, got {}x{}",
            path.display(),
            logical.0,
            logical.1,
            actual_viewport.0,
            actual_viewport.1
        ));
    }

    let device_scale_factor = required_number(
        viewport,
        path,
        "deviceScaleFactor",
        "viewport.deviceScaleFactor",
    )?;
    if device_scale_factor != dpr {
        return Err(format!(
            "{}: viewport.deviceScaleFactor must be {dpr}, got {device_scale_factor}",
            path.display()
        ));
    }

    Ok(PhysicalViewport {
        width: physical.0,
        height: physical.1,
    })
}

fn required_object<'a>(
    object: &'a Map<String, Value>,
    path: &Path,
    field: &str,
) -> Result<&'a Map<String, Value>, String> {
    let value = object
        .get(field)
        .ok_or_else(|| format!("{}: missing {field}", path.display()))?;
    value
        .as_object()
        .ok_or_else(|| format!("{}: {field} must be an object", path.display()))
}

fn dimensions(object: &Map<String, Value>, path: &Path, field: &str) -> Result<(u32, u32), String> {
    Ok((
        dimension(object, path, field, "width")?,
        dimension(object, path, field, "height")?,
    ))
}

fn dimension(
    object: &Map<String, Value>,
    path: &Path,
    field: &str,
    key: &str,
) -> Result<u32, String> {
    let value = object
        .get(key)
        .ok_or_else(|| format!("{}: missing {field}.{key}", path.display()))?;
    let number = value
        .as_f64()
        .ok_or_else(|| format!("{}: {field}.{key} must be a number", path.display()))?;
    if !number.is_finite() || number.fract() != 0.0 || number < 0.0 || number > u32::MAX as f64 {
        return Err(format!(
            "{}: {field}.{key} must be an integer between 0 and {}",
            path.display(),
            u32::MAX
        ));
    }
    Ok(number as u32)
}

fn required_number(
    object: &Map<String, Value>,
    path: &Path,
    key: &str,
    field: &str,
) -> Result<f64, String> {
    let value = object
        .get(key)
        .ok_or_else(|| format!("{}: missing {field}", path.display()))?;
    let number = value
        .as_f64()
        .ok_or_else(|| format!("{}: {field} must be a number", path.display()))?;
    if !number.is_finite() {
        return Err(format!("{}: {field} must be finite", path.display()));
    }
    Ok(number)
}
