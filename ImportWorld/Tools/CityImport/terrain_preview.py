"""Rendered alignment evidence: full extent and identical detail views with/without buildings."""
import json
import time
import traceback
from pathlib import Path
import unreal
out=Path(unreal.Paths.project_dir())/'ImportWorld/Results/CityTerrain'
result={'success':False}
try:
    unreal.EditorPythonScripting.set_keep_python_script_alive(True)
    levels=unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)
    assert levels.load_level('/Game/ThirdPerson/Maps/Saint-Petersburg')
    data=json.loads((out/'terrain.json').read_text('utf8'))
    subsystem=unreal.get_editor_subsystem(unreal.EditorActorSubsystem)
    actors=subsystem.get_all_level_actors()
    houses=[a for a in actors if a.actor_has_tag('SPB_GENERATED_TEST_V2')]
    terrains=[a for a in actors if a.actor_has_tag('SPB_TERRAIN_GEOREFERENCED')]
    assert len(terrains)==4
    assert all(a.actor_has_tag('SPB_GEO_EAST_SOUTH_UP') for a in houses),'Unconverted building groups remain'
    coverage=[]
    for a in terrains:
        origin,extent=a.get_actor_bounds(False)
        tile=next(t for t in data['tiles'] if t['name']==a.get_actor_label())
        got=[origin.x-extent.x,origin.y-extent.y,origin.x+extent.x,origin.y+extent.y]
        b=tile['bounds_cm'];expected=[b[0],-b[3],b[2],-b[1]]
        error=max(abs(x-y) for x,y in zip(got,expected))
        assert error<2,(a.get_actor_label(),error)
        coverage.append({'name':a.get_actor_label(),'bounds_error_cm':error,'bounds_cm':got})
    focus=unreal.Vector(150000,-50000,1000)
    eye=unreal.Vector(150000,-5000,80000)
    rotation=unreal.MathLibrary.find_look_at_rotation(eye,focus)
    unreal.get_editor_subsystem(unreal.UnrealEditorSubsystem).set_level_viewport_camera_info(eye,rotation)
    # Save the useful close editor view, before temporary render changes.
    assert levels.save_current_level()
    for a in houses:a.get_editor_property('instances').set_cull_distances(0,0)
    world=unreal.get_editor_subsystem(unreal.UnrealEditorSubsystem).get_editor_world()
    target=unreal.RenderingLibrary.create_render_target2d(world,1800,1200,unreal.TextureRenderTargetFormat.RTF_RGBA8)
    capture=subsystem.spawn_actor_from_class(unreal.SceneCapture2D,eye,rotation)
    c=capture.get_component_by_class(unreal.SceneCaptureComponent2D)
    c.set_editor_property('texture_target',target);c.set_editor_property('capture_source',unreal.SceneCaptureSource.SCS_FINAL_COLOR_LDR)
    c.set_editor_property('fov_angle',70.);c.set_editor_property('capture_every_frame',False)
    started=time.monotonic()
    def finish(delta):
        if time.monotonic()-started<35:return
        unreal.unregister_slate_post_tick_callback(handle)
        try:
            def shot(name):
                c.capture_scene();unreal.RenderingLibrary.export_render_target(world,target,str(out),name)
                assert (out/name).exists(),name
            shot('SPB_Alignment_Buildings.png')
            for actor in houses:c.hide_actor_components(actor)
            shot('SPB_Alignment_Map.png')
            c.clear_hidden_components()
            # The full-region camera is above the atmosphere/cloud layers.
            # Disable them only for this transient inspection render.
            for actor in actors:
                if actor.get_class().get_name() in ('VolumetricCloud','ExponentialHeightFog','SkyAtmosphere'):
                    for component in actor.get_components_by_class(unreal.SceneComponent):component.set_visibility(False)
            b=data['bounds_m'];cx=(b[0]+b[2])*50;cy=-(b[1]+b[3])*50;span=max(b[2]-b[0],b[3]-b[1])*100
            e=unreal.Vector(cx,cy+span*.45,span*.8);f=unreal.Vector(cx,cy,0)
            capture.set_actor_location(e,False,False);capture.set_actor_rotation(unreal.MathLibrary.find_look_at_rotation(e,f),False)
            shot('SPB_Terrain_Overview.png')
            result.update({'success':True,'coordinate_basis':'East/South/Up; corrected handedness','terrain_coverage':coverage,'houses':len(houses),'quarantined':[a.get_actor_label() for a in houses if a.actor_has_tag('SPB_QUARANTINED_SOURCE')]})
        except Exception as error:
            result.update({'error':str(error),'traceback':traceback.format_exc()})
        finally:
            (out/'render_verification.json').write_text(json.dumps(result,indent=2),encoding='utf8')
            subsystem.destroy_actor(capture);unreal.SystemLibrary.quit_editor()
    handle=unreal.register_slate_post_tick_callback(finish)
except Exception as error:
    result.update({'error':str(error),'traceback':traceback.format_exc()})
    (out/'render_verification.json').write_text(json.dumps(result,indent=2),encoding='utf8')
    unreal.log_error(result['traceback']);unreal.SystemLibrary.quit_editor()
