use anyhow::{Result, anyhow, bail};
use byteorder::{ByteOrder, LittleEndian};
use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, Shape, TextureId};

use crate::save::SaveFile;

const ICON_FILE_MAGIC: u32 = 0x0001_0000;
const ICON_TEXTURE_DIM: usize = 128;
const ICON_TEXTURE_PIXELS: usize = ICON_TEXTURE_DIM * ICON_TEXTURE_DIM;
const ICON_TEXTURE_BYTES: usize = ICON_TEXTURE_PIXELS * 2;

#[derive(Clone)]
pub struct SaveIconPreview {
    texture: ColorImage,
    triangles: Vec<IconTriangle>,
    center: [f32; 3],
    extent: f32,
    pub active_icon_name: String,
    pub view_icon_name: String,
    pub copy_icon_name: String,
    pub delete_icon_name: String,
}

#[derive(Clone, Copy)]
struct IconTriangle {
    positions: [[f32; 3]; 3],
    uvs: [[f32; 2]; 3],
}

impl SaveIconPreview {
    pub fn from_save(save: &SaveFile) -> Result<Option<Self>> {
        let Some(icon_sys_bytes) = save.files.iter().find_map(|(entry, data)| {
            (entry.name == "icon.sys" && data.len() >= 964 && data.starts_with(b"PS2D"))
                .then_some(data.as_slice())
        }) else {
            return Ok(None);
        };

        let icon_sys = parse_icon_sys(icon_sys_bytes)?;
        let active_icon_name = [
            icon_sys.view_icon_name.as_str(),
            icon_sys.copy_icon_name.as_str(),
            icon_sys.delete_icon_name.as_str(),
        ]
        .into_iter()
        .find(|name| !name.is_empty() && save.files.iter().any(|(entry, _)| entry.name == *name))
        .ok_or_else(|| anyhow!("icon.sys references icon files that are not present in this save"))?
        .to_string();

        let icon_bytes = save
            .files
            .iter()
            .find(|(entry, _)| entry.name == active_icon_name)
            .map(|(_, data)| data.as_slice())
            .ok_or_else(|| anyhow!("selected icon file is missing from the save"))?;

        let parsed = ParsedIcon::parse(icon_bytes)?;
        Ok(Some(Self {
            texture: parsed.texture,
            triangles: parsed.triangles,
            center: parsed.center,
            extent: parsed.extent,
            active_icon_name,
            view_icon_name: icon_sys.view_icon_name,
            copy_icon_name: icon_sys.copy_icon_name,
            delete_icon_name: icon_sys.delete_icon_name,
        }))
    }

    pub fn texture_image(&self) -> &ColorImage {
        &self.texture
    }

    pub fn paint(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        texture_id: TextureId,
        yaw: f32,
        pitch: f32,
    ) {
        painter.rect_filled(rect, 6.0, painter.ctx().style().visuals.extreme_bg_color);

        let mut triangles = self
            .triangles
            .iter()
            .filter_map(|triangle| {
                project_triangle(triangle, self.center, self.extent, rect, yaw, pitch)
            })
            .collect::<Vec<_>>();
        triangles.sort_by(|left, right| left.depth.total_cmp(&right.depth));

        let mut mesh = egui::epaint::Mesh::with_texture(texture_id);
        for triangle in triangles {
            let base = mesh.vertices.len() as u32;
            for vertex in 0..3 {
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: triangle.screen[vertex],
                    uv: Pos2::new(triangle.uvs[vertex][0], triangle.uvs[vertex][1]),
                    color: Color32::WHITE,
                });
            }
            mesh.indices.extend_from_slice(&[base, base + 1, base + 2]);
        }

        if !mesh.indices.is_empty() {
            painter.add(Shape::mesh(mesh));
        }
    }
}

struct IconSysInfo {
    view_icon_name: String,
    copy_icon_name: String,
    delete_icon_name: String,
}

struct ParsedIcon {
    texture: ColorImage,
    triangles: Vec<IconTriangle>,
    center: [f32; 3],
    extent: f32,
}

struct ProjectedTriangle {
    depth: f32,
    screen: [Pos2; 3],
    uvs: [[f32; 2]; 3],
}

impl ParsedIcon {
    fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 20 {
            bail!("icon file is truncated");
        }

        let magic = LittleEndian::read_u32(&data[0..4]);
        if magic != ICON_FILE_MAGIC {
            bail!("unsupported icon file magic: 0x{magic:08X}");
        }

        let shape_count = LittleEndian::read_u32(&data[4..8]) as usize;
        let texture_type = LittleEndian::read_u32(&data[8..12]);
        let vertex_count = LittleEndian::read_u32(&data[16..20]) as usize;
        if shape_count == 0 || vertex_count == 0 || vertex_count % 3 != 0 {
            bail!("icon file has invalid shape or vertex counts");
        }

        let stride = (shape_count + 2) * 8;
        let vertex_bytes = vertex_count
            .checked_mul(stride)
            .ok_or_else(|| anyhow!("icon file vertex section is too large"))?;
        let vertex_offset = 20;
        let vertex_end = vertex_offset + vertex_bytes;
        if data.len() < vertex_end {
            bail!("icon file is truncated in the vertex section");
        }

        let mut triangles = Vec::with_capacity(vertex_count / 3);
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for triangle_index in 0..(vertex_count / 3) {
            let mut positions = [[0.0; 3]; 3];
            let mut uvs = [[0.0; 2]; 3];
            for vertex_index in 0..3 {
                let index = triangle_index * 3 + vertex_index;
                let base = vertex_offset + index * stride;
                positions[vertex_index] = unpack_vec3_fixed(&data[base..base + 8]);
                for axis in 0..3 {
                    min[axis] = min[axis].min(positions[vertex_index][axis]);
                    max[axis] = max[axis].max(positions[vertex_index][axis]);
                }

                let uv_offset = base + (shape_count + 1) * 8;
                uvs[vertex_index] = unpack_uv(&data[uv_offset..uv_offset + 8]);
            }
            triangles.push(IconTriangle { positions, uvs });
        }

        let center = [
            (min[0] + max[0]) * 0.5,
            (min[1] + max[1]) * 0.5,
            (min[2] + max[2]) * 0.5,
        ];
        let extent = ((max[0] - min[0]) * 0.5)
            .max((max[1] - min[1]) * 0.5)
            .max((max[2] - min[2]) * 0.5)
            .max(1.0);

        let texture = decode_texture(data, vertex_end, texture_type)?;
        Ok(Self {
            texture,
            triangles,
            center,
            extent,
        })
    }
}

fn parse_icon_sys(data: &[u8]) -> Result<IconSysInfo> {
    if data.len() < 452 || !data.starts_with(b"PS2D") {
        bail!("invalid icon.sys file");
    }

    Ok(IconSysInfo {
        view_icon_name: String::from_utf8_lossy(zero_terminated(&data[260..324])).into_owned(),
        copy_icon_name: String::from_utf8_lossy(zero_terminated(&data[324..388])).into_owned(),
        delete_icon_name: String::from_utf8_lossy(zero_terminated(&data[388..452])).into_owned(),
    })
}

fn decode_texture(data: &[u8], min_offset: usize, texture_type: u32) -> Result<ColorImage> {
    if matches!(texture_type, 6 | 7)
        && let Some(offset) = data.len().checked_sub(ICON_TEXTURE_BYTES)
        && offset >= min_offset
    {
        return decode_uncompressed_texture(&data[offset..offset + ICON_TEXTURE_BYTES]);
    }

    if matches!(texture_type, 6 | 7)
        && let Some((offset, compressed_len)) = find_compressed_texture_segment(data, min_offset)
    {
        let encoded = data
            .get(offset + 4..offset + 4 + compressed_len)
            .ok_or_else(|| anyhow!("compressed icon texture is truncated"))?;
        return decode_compressed_texture(encoded);
    }

    bail!("unsupported icon texture type: {texture_type}")
}

fn find_compressed_texture_segment(data: &[u8], min_offset: usize) -> Option<(usize, usize)> {
    for offset in min_offset..data.len().saturating_sub(4) {
        let compressed_len = LittleEndian::read_u32(&data[offset..offset + 4]) as usize;
        if offset + 4 + compressed_len == data.len() {
            return Some((offset, compressed_len));
        }
    }
    None
}

fn decode_uncompressed_texture(data: &[u8]) -> Result<ColorImage> {
    if data.len() != ICON_TEXTURE_BYTES {
        bail!("icon texture payload length is invalid");
    }

    let mut pixels = Vec::with_capacity(ICON_TEXTURE_PIXELS);
    for texel in data.chunks_exact(2) {
        pixels.push(rgb5a1_to_color(LittleEndian::read_u16(texel)));
    }
    Ok(ColorImage::new(
        [ICON_TEXTURE_DIM, ICON_TEXTURE_DIM],
        pixels,
    ))
}

fn decode_compressed_texture(data: &[u8]) -> Result<ColorImage> {
    let mut texels = Vec::with_capacity(ICON_TEXTURE_PIXELS);
    let mut cursor = 0;
    while cursor + 2 <= data.len() && texels.len() < ICON_TEXTURE_PIXELS {
        let code = LittleEndian::read_u16(&data[cursor..cursor + 2]);
        cursor += 2;
        if code < 0xFF00 {
            let texel = data
                .get(cursor..cursor + 2)
                .ok_or_else(|| anyhow!("compressed icon texture is truncated"))?;
            let value = LittleEndian::read_u16(texel);
            cursor += 2;
            texels.extend(std::iter::repeat_n(value, code as usize));
        } else {
            let count = (0xFFFF - code) as usize;
            let byte_len = count * 2;
            let raw = data
                .get(cursor..cursor + byte_len)
                .ok_or_else(|| anyhow!("compressed icon texture is truncated"))?;
            for texel in raw.chunks_exact(2) {
                texels.push(LittleEndian::read_u16(texel));
            }
            cursor += byte_len;
        }
    }

    if texels.len() != ICON_TEXTURE_PIXELS {
        bail!("compressed icon texture did not expand to 128x128 pixels");
    }

    let pixels = texels.into_iter().map(rgb5a1_to_color).collect::<Vec<_>>();
    Ok(ColorImage::new(
        [ICON_TEXTURE_DIM, ICON_TEXTURE_DIM],
        pixels,
    ))
}

fn rgb5a1_to_color(pixel: u16) -> Color32 {
    let expand = |value: u16| -> u8 { ((value << 3) | (value >> 2)) as u8 };
    Color32::from_rgb(
        expand(pixel & 0x1F),
        expand((pixel >> 5) & 0x1F),
        expand((pixel >> 10) & 0x1F),
    )
}

fn unpack_vec3_fixed(data: &[u8]) -> [f32; 3] {
    [
        LittleEndian::read_i16(&data[0..2]) as f32 / 4096.0,
        LittleEndian::read_i16(&data[2..4]) as f32 / 4096.0,
        LittleEndian::read_i16(&data[4..6]) as f32 / 4096.0,
    ]
}

fn unpack_uv(data: &[u8]) -> [f32; 2] {
    let u = LittleEndian::read_i16(&data[0..2]) as f32 / 4096.0;
    let v = LittleEndian::read_i16(&data[2..4]) as f32 / 4096.0;
    [u.clamp(0.0, 1.0), (1.0 - v).clamp(0.0, 1.0)]
}

fn zero_terminated(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len());
    &bytes[..end]
}

fn project_triangle(
    triangle: &IconTriangle,
    center: [f32; 3],
    extent: f32,
    rect: Rect,
    yaw: f32,
    pitch: f32,
) -> Option<ProjectedTriangle> {
    let mut screen = [Pos2::ZERO; 3];
    let mut depth = 0.0;
    let scale = rect.width().min(rect.height()) * 0.36 / extent;

    for (index, position) in triangle.positions.iter().enumerate() {
        let translated = [
            position[0] - center[0],
            position[1] - center[1],
            position[2] - center[2],
        ];
        let rotated = rotate_point(translated, yaw, pitch);
        let x = rect.center().x + rotated[0] * scale;
        let y = rect.center().y - rotated[1] * scale;
        screen[index] = Pos2::new(x, y);
        depth += rotated[2];
    }

    let signed_area = (screen[1].x - screen[0].x) * (screen[2].y - screen[0].y)
        - (screen[1].y - screen[0].y) * (screen[2].x - screen[0].x);
    if signed_area <= 0.0001 {
        return None;
    }

    Some(ProjectedTriangle {
        depth: depth / 3.0,
        screen,
        uvs: triangle.uvs,
    })
}

fn rotate_point(point: [f32; 3], yaw: f32, pitch: f32) -> [f32; 3] {
    let (sin_yaw, cos_yaw) = yaw.sin_cos();
    let (sin_pitch, cos_pitch) = pitch.sin_cos();

    let x = point[0] * cos_yaw + point[2] * sin_yaw;
    let z = -point[0] * sin_yaw + point[2] * cos_yaw;
    let y = point[1] * cos_pitch - z * sin_pitch;
    let z = point[1] * sin_pitch + z * cos_pitch;
    [x, y, z]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_icon_sys_names() {
        let mut bytes = vec![0_u8; 964];
        bytes[0..4].copy_from_slice(b"PS2D");
        bytes[260..272].copy_from_slice(b"view.ico\0\0\0\0");
        bytes[324..336].copy_from_slice(b"copy.ico\0\0\0\0");
        bytes[388..399].copy_from_slice(b"del.ico\0\0\0\0");

        let parsed = parse_icon_sys(&bytes).unwrap();
        assert_eq!(parsed.view_icon_name, "view.ico");
        assert_eq!(parsed.copy_icon_name, "copy.ico");
        assert_eq!(parsed.delete_icon_name, "del.ico");
    }

    #[test]
    fn parses_minimal_icon_model() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&ICON_FILE_MAGIC.to_le_bytes());
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&6_u32.to_le_bytes());
        bytes.extend_from_slice(&0x3F80_0000_u32.to_le_bytes());
        bytes.extend_from_slice(&3_u32.to_le_bytes());

        for (pos, uv) in [
            ([0_i16, 0, 0], [0_i16, 0]),
            ([4096_i16, 0, 0], [4096_i16, 0]),
            ([0_i16, 4096, 0], [0_i16, 4096]),
        ] {
            for value in [pos[0], pos[1], pos[2], 0_i16] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            for value in [0_i16, 0, 4096, 0] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(&uv[0].to_le_bytes());
            bytes.extend_from_slice(&uv[1].to_le_bytes());
            bytes.extend_from_slice(&[0x7F, 0x7F, 0x7F, 0x80]);
        }

        for _ in 0..ICON_TEXTURE_PIXELS {
            bytes.extend_from_slice(&0x7FFF_u16.to_le_bytes());
        }

        let parsed = ParsedIcon::parse(&bytes).unwrap();
        assert_eq!(parsed.triangles.len(), 1);
        assert_eq!(parsed.texture.size, [128, 128]);
    }
}
