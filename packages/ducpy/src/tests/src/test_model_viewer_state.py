"""The saved 3D view of a model survives a round trip."""

import ducpy as duc
import pytest
from ducpy.classes.ElementsClass import (
    Viewer3DCamera, Viewer3DClipping, Viewer3DClipPlane, Viewer3DDisplay, Viewer3DExplode,
    Viewer3DGrid, Viewer3DMaterial, Viewer3DState, Viewer3DStudio, Viewer3DZebra,
)


def make_view(**settings) -> Viewer3DState:
    plane = Viewer3DClipPlane(enabled=False, value=0)
    return Viewer3DState(
        camera=Viewer3DCamera(
            control="orbit", ortho=True, up="Z", position=[40, -40, 40], quaternion=[0, 0, 0, 1],
            target=[0, 0, 0], zoom=1, pan_speed=1, rotate_speed=1, zoom_speed=1, holroyd=True,
        ),
        display=Viewer3DDisplay(
            wireframe=False, transparent=False, black_edges=True,
            grid=Viewer3DGrid(type="uniform", value=False), axes_visible=False, axes_at_origin=False,
        ),
        material=Viewer3DMaterial(
            metalness=0.3, roughness=0.65, default_opacity=0.5, edge_color=0x707070,
            ambient_intensity=1, direct_intensity=1.1,
        ),
        clipping=Viewer3DClipping(
            x=plane, y=plane, z=plane, intersection=False, show_planes=False, object_color_caps=False,
        ),
        explode=Viewer3DExplode(active=False, value=0),
        zebra=Viewer3DZebra(
            active=False, stripe_count=9, stripe_direction=0, color_scheme="blackwhite", opacity=1,
            mapping_mode="reflection",
        ),
        **settings,
    )


def round_trip(path, viewer_state: Viewer3DState):
    code = "from build123d import *\nfrom ocp_vscode import show\nshow(Box(20, 12, 8) + Pos(0, 0, 8) * Cylinder(4, 8))\n"
    model = (
        duc.ElementBuilder().with_id("model-with-view").with_size(400, 300)
        .build_model_element().with_code(code).with_viewer_state(viewer_state).build()
    )
    duc.serialize_duc(name="viewer-state", elements=[model], output_path=str(path))
    return duc.parse_duc(str(path)).elements[0].viewer_state


def test_studio_settings_survive(tmp_path):
    studio = Viewer3DStudio(
        active=True, environment="https://example.com/sky.hdr", env_intensity=1.5, env_rotation=90,
        high_res_environment=True, background="gradient", tone_mapping="ACES", exposure=1.25,
        texture_mapping="triplanar", shadow_intensity=0.75, shadow_softness=0.25, ao_intensity=2,
        metalness=1, roughness=0.25,
    )
    saved = round_trip(tmp_path / "studio.duc", make_view(studio=studio)).studio
    assert {name: saved[name] for name in vars(studio)} == vars(studio)


def test_studio_is_off_by_default(tmp_path):
    saved = round_trip(tmp_path / "plain.duc", make_view()).studio
    assert {name: saved[name] for name in vars(Viewer3DStudio())} == pytest.approx(vars(Viewer3DStudio()))
