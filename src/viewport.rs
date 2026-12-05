use eframe::glow::{self, HasContext};
use glam::{Mat4, Vec3};

use crate::mesh_gen::{DiceMesh, MeshVertex};

#[derive(Debug, Clone, Copy)]
pub struct OrbitCamera {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            yaw: 0.65,
            pitch: 0.42,
            distance: 44.0,
        }
    }
}

impl OrbitCamera {
    pub fn eye_position(&self) -> Vec3 {
        let cp = self.pitch.cos();
        Vec3::new(
            self.distance * cp * self.yaw.sin(),
            self.distance * self.pitch.sin(),
            self.distance * cp * self.yaw.cos(),
        )
    }

    pub fn view_matrix(&self) -> Mat4 {
        Mat4::look_at_rh(self.eye_position(), Vec3::ZERO, Vec3::Y)
    }

    pub fn projection_matrix(&self, aspect: f32) -> Mat4 {
        Mat4::perspective_rh_gl(40.0_f32.to_radians(), aspect.max(0.01), 0.5, 500.0)
    }

    /// Orient the camera to look directly at a face with outward normal `n`.
    pub fn focus_normal(&mut self, n: Vec3) {
        let n = n.normalize_or_zero();
        if n.length_squared() < 0.5 {
            return;
        }
        self.pitch = n.y.clamp(-0.98, 0.98).asin();
        self.yaw = n.x.atan2(n.z);
    }
}

pub struct DiceGlRenderer {
    program: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ebo: glow::Buffer,
    index_count: i32,
    uploaded_generation: u64,
}

impl DiceGlRenderer {
    pub fn new(gl: &glow::Context) -> Self {
        #[cfg(target_arch = "wasm32")]
        let shader_header = "#version 300 es\nprecision highp float;\n";
        #[cfg(not(target_arch = "wasm32"))]
        let shader_header = "#version 330 core\n";

        let vert_src = format!(
            r#"{shader_header}
layout(location = 0) in vec3 a_pos;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in float a_is_ink;
layout(location = 3) in float a_face_index;

uniform mat4 u_mvp;
uniform mat4 u_model;

out vec3 v_world_pos;
out vec3 v_normal;
out float v_is_ink;
out float v_face_index;

void main() {{
    vec4 wp = u_model * vec4(a_pos, 1.0);
    v_world_pos = wp.xyz;
    v_normal = mat3(u_model) * a_normal;
    v_is_ink = a_is_ink;
    v_face_index = a_face_index;
    gl_Position = u_mvp * vec4(a_pos, 1.0);
}}
"#
        );

        let frag_src = format!(
            r#"{shader_header}
in vec3 v_world_pos;
in vec3 v_normal;
in float v_is_ink;
in float v_face_index;

uniform vec3 u_camera_pos;
uniform vec3 u_body_color;
uniform vec3 u_ink_color;
uniform float u_selected_face;
uniform float u_wireframe_tint;

out vec4 o_color;

void main() {{
    vec3 N = normalize(v_normal);
    vec3 V = normalize(u_camera_pos - v_world_pos);

    vec3 base = mix(u_body_color, u_ink_color, clamp(v_is_ink, 0.0, 1.0));
    if (v_is_ink > 1.5) {{
        base = vec3(0.76, 0.80, 0.86);
    }}

    // Subtle highlight on the selected face body so editing feedback is immediate.
    if (u_selected_face >= 0.0 && abs(v_face_index - u_selected_face) < 0.25 && v_is_ink < 0.5) {{
        base = mix(base, vec3(0.35, 0.80, 1.0), 0.22);
    }}

    // 3-point studio lighting
    vec3 L1 = normalize(vec3(0.6, 0.9, 0.7));
    vec3 L2 = normalize(vec3(-0.8, 0.3, -0.5));
    vec3 L3 = normalize(vec3(0.1, -0.8, 0.4));

    float diff1 = max(dot(N, L1), 0.0);
    float diff2 = max(dot(N, L2), 0.0) * 0.35;
    float diff3 = max(dot(N, L3), 0.0) * 0.18;

    vec3 H1 = normalize(L1 + V);
    float spec = pow(max(dot(N, H1), 0.0), 48.0) * mix(0.32, 0.12, clamp(v_is_ink, 0.0, 1.0));

    vec3 color = base * (0.24 + diff1 * 0.78 + diff2 + diff3) + vec3(spec);

    if (u_wireframe_tint > 0.5) {{
        color = vec3(0.92, 0.96, 1.0);
    }}

    o_color = vec4(color, 1.0);
}}
"#
        );

        unsafe {
            let program = gl.create_program().expect("Cannot create GL program");
            let vs = compile_shader(gl, glow::VERTEX_SHADER, &vert_src);
            let fs = compile_shader(gl, glow::FRAGMENT_SHADER, &frag_src);
            gl.attach_shader(program, vs);
            gl.attach_shader(program, fs);
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                panic!("Shader link failed: {}", gl.get_program_info_log(program));
            }
            gl.detach_shader(program, vs);
            gl.detach_shader(program, fs);
            gl.delete_shader(vs);
            gl.delete_shader(fs);

            let vao = gl.create_vertex_array().expect("Cannot create VAO");
            let vbo = gl.create_buffer().expect("Cannot create VBO");
            let ebo = gl.create_buffer().expect("Cannot create EBO");

            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));

            let stride = std::mem::size_of::<MeshVertex>() as i32;
            // position (3 floats)
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
            // normal (3 floats)
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, stride, 12);
            // is_ink (1 float)
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(2, 1, glow::FLOAT, false, stride, 24);
            // face_index (1 float)
            gl.enable_vertex_attrib_array(3);
            gl.vertex_attrib_pointer_f32(3, 1, glow::FLOAT, false, stride, 28);

            gl.bind_vertex_array(None);

            Self {
                program,
                vao,
                vbo,
                ebo,
                index_count: 0,
                uploaded_generation: 0,
            }
        }
    }

    pub fn upload_if_needed(&mut self, gl: &glow::Context, mesh: &DiceMesh, generation: u64) {
        if self.uploaded_generation == generation {
            return;
        }
        unsafe {
            gl.bind_vertex_array(Some(self.vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            let v_bytes = std::slice::from_raw_parts(
                mesh.vertices.as_ptr() as *const u8,
                mesh.vertices.len() * std::mem::size_of::<MeshVertex>(),
            );
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, v_bytes, glow::DYNAMIC_DRAW);

            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(self.ebo));
            let i_bytes = std::slice::from_raw_parts(
                mesh.indices.as_ptr() as *const u8,
                mesh.indices.len() * std::mem::size_of::<u32>(),
            );
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, i_bytes, glow::DYNAMIC_DRAW);

            gl.bind_vertex_array(None);
        }
        self.index_count = mesh.indices.len() as i32;
        self.uploaded_generation = generation;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &self,
        gl: &glow::Context,
        aspect: f32,
        camera: OrbitCamera,
        body_color: [f32; 3],
        ink_color: [f32; 3],
        selected_face: Option<usize>,
        wireframe: bool,
    ) {
        if self.index_count == 0 {
            return;
        }
        let view = camera.view_matrix();
        let proj = camera.projection_matrix(aspect);
        let model = Mat4::IDENTITY;
        let mvp = proj * view * model;
        let eye = camera.eye_position();

        unsafe {
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LESS);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.enable(glow::CULL_FACE);
            gl.cull_face(glow::BACK);

            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.vao));

            let loc_mvp = gl.get_uniform_location(self.program, "u_mvp");
            let loc_model = gl.get_uniform_location(self.program, "u_model");
            let loc_cam = gl.get_uniform_location(self.program, "u_camera_pos");
            let loc_body = gl.get_uniform_location(self.program, "u_body_color");
            let loc_ink = gl.get_uniform_location(self.program, "u_ink_color");
            let loc_sel = gl.get_uniform_location(self.program, "u_selected_face");
            let loc_wire = gl.get_uniform_location(self.program, "u_wireframe_tint");

            gl.uniform_matrix_4_f32_slice(loc_mvp.as_ref(), false, mvp.as_ref());
            gl.uniform_matrix_4_f32_slice(loc_model.as_ref(), false, model.as_ref());
            gl.uniform_3_f32(loc_cam.as_ref(), eye.x, eye.y, eye.z);
            gl.uniform_3_f32(loc_body.as_ref(), body_color[0], body_color[1], body_color[2]);
            gl.uniform_3_f32(loc_ink.as_ref(), ink_color[0], ink_color[1], ink_color[2]);
            gl.uniform_1_f32(
                loc_sel.as_ref(),
                selected_face.map(|i| i as f32).unwrap_or(-1.0),
            );
            gl.uniform_1_f32(loc_wire.as_ref(), 0.0);

            #[cfg(not(target_arch = "wasm32"))]
            if wireframe {
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::LINE);
                gl.uniform_1_f32(loc_wire.as_ref(), 1.0);
                gl.draw_elements(glow::TRIANGLES, self.index_count, glow::UNSIGNED_INT, 0);
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
            } else {
                gl.draw_elements(glow::TRIANGLES, self.index_count, glow::UNSIGNED_INT, 0);
            }

            #[cfg(target_arch = "wasm32")]
            {
                let _ = wireframe;
                gl.draw_elements(glow::TRIANGLES, self.index_count, glow::UNSIGNED_INT, 0);
            }

            gl.bind_vertex_array(None);
            gl.use_program(None);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
        }
    }

    pub fn destroy(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_program(self.program);
            gl.delete_vertex_array(self.vao);
            gl.delete_buffer(self.vbo);
            gl.delete_buffer(self.ebo);
        }
    }
}

unsafe fn compile_shader(gl: &glow::Context, shader_type: u32, src: &str) -> glow::Shader {
    let shader = gl.create_shader(shader_type).expect("Cannot create shader");
    gl.shader_source(shader, src);
    gl.compile_shader(shader);
    if !gl.get_shader_compile_status(shader) {
        panic!("Shader compile failed: {}", gl.get_shader_info_log(shader));
    }
    shader
}
