//! Draws egui onto the game's back buffer with the game's own D3D11 device.

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState, ID3D11DepthStencilView, ID3D11Device,
    ID3D11DeviceContext, ID3D11DomainShader, ID3D11GeometryShader, ID3D11HullShader,
    ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
    D3D11_RENDER_TARGET_VIEW_DESC, D3D11_RTV_DIMENSION_TEXTURE2D,
    D3D11_SIMULTANEOUS_RENDER_TARGET_COUNT, D3D11_TEXTURE2D_DESC, D3D11_VIEWPORT,
    D3D11_VIEWPORT_AND_SCISSORRECT_OBJECT_COUNT_PER_PIPELINE,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_TYPELESS, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_FORMAT_B8G8R8A8_UNORM_SRGB, DXGI_FORMAT_R10G10B10A2_TYPELESS,
    DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R8G8B8A8_TYPELESS, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain;

const VIEWPORTS: usize = D3D11_VIEWPORT_AND_SCISSORRECT_OBJECT_COUNT_PER_PIPELINE as usize;
const TARGETS: usize = D3D11_SIMULTANEOUS_RENDER_TARGET_COUNT as usize;

pub(super) struct Painter {
    renderer: egui_directx11::Renderer,
}

impl Painter {
    pub(super) fn new(swap_chain: &IDXGISwapChain) -> Result<Self, String> {
        let device: ID3D11Device =
            unsafe { swap_chain.GetDevice() }.map_err(|e| format!("GetDevice: {e}"))?;
        let renderer = egui_directx11::Renderer::new(&device)
            .map_err(|e| format!("egui renderer: {e}"))?;
        Ok(Self { renderer })
    }

    pub(super) fn paint(
        &mut self,
        swap_chain: &IDXGISwapChain,
        ctx: &egui::Context,
        output: egui_directx11::RendererOutput,
    ) -> Result<(), String> {
        let device: ID3D11Device =
            unsafe { swap_chain.GetDevice() }.map_err(|e| format!("GetDevice: {e}"))?;
        let context: ID3D11DeviceContext =
            unsafe { device.GetImmediateContext() }.map_err(|e| format!("GetImmediateContext: {e}"))?;
        let back_buffer: ID3D11Texture2D =
            unsafe { swap_chain.GetBuffer(0) }.map_err(|e| format!("GetBuffer: {e}"))?;

        let mut texture_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { back_buffer.GetDesc(&mut texture_desc) };
        let view_desc = view_format(texture_desc.Format).map(|format| {
            let mut desc = D3D11_RENDER_TARGET_VIEW_DESC::default();
            desc.Format = format;
            desc.ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2D;
            desc
        });
        let mut view: Option<ID3D11RenderTargetView> = None;
        unsafe {
            device.CreateRenderTargetView(
                &back_buffer,
                view_desc.as_ref().map(|d| d as *const _),
                Some(&mut view),
            )
        }
        .map_err(|e| format!("CreateRenderTargetView: {e}"))?;
        let view = view.ok_or("CreateRenderTargetView returned no view")?;

        let mut saved = Saved::default();
        unsafe {
            saved.save(&context);

            context.GSSetShader(None, None);
            context.HSSetShader(None, None);
            context.DSSetShader(None, None);
        }
        let result = self.renderer.render(&context, &view, ctx, output);
        unsafe { saved.restore(&context) };
        result.map_err(|e| format!("egui render: {e}"))
    }
}

#[derive(Default)]
struct Saved {
    topology: D3D_PRIMITIVE_TOPOLOGY,
    input_layout: Option<ID3D11InputLayout>,
    vertex_buffer: Option<ID3D11Buffer>,
    vertex_stride: u32,
    vertex_offset: u32,
    index_buffer: Option<ID3D11Buffer>,
    index_format: DXGI_FORMAT,
    index_offset: u32,
    vertex_shader: Option<ID3D11VertexShader>,
    hull_shader: Option<ID3D11HullShader>,
    domain_shader: Option<ID3D11DomainShader>,
    geometry_shader: Option<ID3D11GeometryShader>,
    pixel_shader: Option<ID3D11PixelShader>,
    pixel_resource: [Option<ID3D11ShaderResourceView>; 1],
    pixel_sampler: [Option<ID3D11SamplerState>; 1],
    raster_state: Option<ID3D11RasterizerState>,
    viewports: [D3D11_VIEWPORT; VIEWPORTS],
    viewport_count: u32,
    scissors: [RECT; VIEWPORTS],
    scissor_count: u32,
    render_targets: [Option<ID3D11RenderTargetView>; TARGETS],
    depth_view: Option<ID3D11DepthStencilView>,
    blend_state: Option<ID3D11BlendState>,
    blend_factor: [f32; 4],
    blend_mask: u32,
    depth_state: Option<ID3D11DepthStencilState>,
    stencil_ref: u32,
}

impl Saved {
    unsafe fn save(&mut self, c: &ID3D11DeviceContext) {
        self.topology = c.IAGetPrimitiveTopology();
        self.input_layout = c.IAGetInputLayout().ok();
        c.IAGetVertexBuffers(
            0,
            1,
            Some(&mut self.vertex_buffer),
            Some(&mut self.vertex_stride),
            Some(&mut self.vertex_offset),
        );
        c.IAGetIndexBuffer(
            Some(&mut self.index_buffer),
            Some(&mut self.index_format),
            Some(&mut self.index_offset),
        );
        c.VSGetShader(&mut self.vertex_shader, None, None);
        c.HSGetShader(&mut self.hull_shader, None, None);
        c.DSGetShader(&mut self.domain_shader, None, None);
        c.GSGetShader(&mut self.geometry_shader, None, None);
        c.PSGetShader(&mut self.pixel_shader, None, None);
        c.PSGetShaderResources(0, Some(&mut self.pixel_resource));
        c.PSGetSamplers(0, Some(&mut self.pixel_sampler));
        self.raster_state = c.RSGetState().ok();
        self.viewport_count = VIEWPORTS as u32;
        c.RSGetViewports(&mut self.viewport_count, Some(self.viewports.as_mut_ptr()));
        self.scissor_count = VIEWPORTS as u32;
        c.RSGetScissorRects(&mut self.scissor_count, Some(self.scissors.as_mut_ptr()));
        c.OMGetRenderTargets(Some(&mut self.render_targets), Some(&mut self.depth_view));
        c.OMGetBlendState(
            Some(&mut self.blend_state),
            Some(&mut self.blend_factor),
            Some(&mut self.blend_mask),
        );
        c.OMGetDepthStencilState(Some(&mut self.depth_state), Some(&mut self.stencil_ref));
    }

    unsafe fn restore(&mut self, c: &ID3D11DeviceContext) {
        c.IASetPrimitiveTopology(self.topology);
        c.IASetInputLayout(self.input_layout.as_ref());
        c.IASetVertexBuffers(
            0,
            1,
            Some(&self.vertex_buffer),
            Some(&self.vertex_stride),
            Some(&self.vertex_offset),
        );
        c.IASetIndexBuffer(self.index_buffer.as_ref(), self.index_format, self.index_offset);
        c.VSSetShader(self.vertex_shader.as_ref(), None);
        c.HSSetShader(self.hull_shader.as_ref(), None);
        c.DSSetShader(self.domain_shader.as_ref(), None);
        c.GSSetShader(self.geometry_shader.as_ref(), None);
        c.PSSetShader(self.pixel_shader.as_ref(), None);
        c.PSSetShaderResources(0, Some(&self.pixel_resource));
        c.PSSetSamplers(0, Some(&self.pixel_sampler));
        c.RSSetState(self.raster_state.as_ref());
        c.RSSetViewports(Some(&self.viewports[..self.viewport_count as usize]));
        c.RSSetScissorRects(Some(&self.scissors[..self.scissor_count as usize]));
        c.OMSetRenderTargets(Some(&self.render_targets), self.depth_view.as_ref());
        c.OMSetBlendState(self.blend_state.as_ref(), Some(&self.blend_factor), self.blend_mask);
        c.OMSetDepthStencilState(self.depth_state.as_ref(), self.stencil_ref);
    }
}

fn view_format(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match format {
        DXGI_FORMAT_R8G8B8A8_TYPELESS | DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => {
            Some(DXGI_FORMAT_R8G8B8A8_UNORM)
        }
        DXGI_FORMAT_B8G8R8A8_TYPELESS | DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => {
            Some(DXGI_FORMAT_B8G8R8A8_UNORM)
        }
        DXGI_FORMAT_R10G10B10A2_TYPELESS | DXGI_FORMAT_R10G10B10A2_UNORM => {
            Some(DXGI_FORMAT_R10G10B10A2_UNORM)
        }
        _ => None,
    }
}
