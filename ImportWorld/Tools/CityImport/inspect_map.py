"""Read-only Unreal inspection. Run only inside UnrealEditor-Cmd Python."""
import collections
import json
from pathlib import Path
import unreal

out=Path(unreal.Paths.project_dir())/'ImportWorld/Results/CityImport'
out.mkdir(parents=True,exist_ok=True)
result={'map':'/Game/ThirdPerson/Maps/Saint-Petersburg','samples':[],'classes':{},'meshes':{}}
try:
    levels=unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)
    assert levels.load_level(result['map']), 'Map failed to load'
    actors=unreal.get_editor_subsystem(unreal.EditorActorSubsystem).get_all_level_actors()
    classes=collections.Counter();meshes=collections.Counter()
    for actor in actors:
        classes[actor.get_class().get_name()]+=1
        components=actor.get_components_by_class(unreal.StaticMeshComponent)
        for c in components:
            asset=c.static_mesh
            if asset:meshes[asset.get_path_name()]+=1
        if len(result['samples'])<70:
            p=actor.get_actor_location();r=actor.get_actor_rotation();s=actor.get_actor_scale3d()
            result['samples'].append({'label':actor.get_actor_label(),'class':actor.get_class().get_name(),'location':[p.x,p.y,p.z],'rotation':[r.pitch,r.yaw,r.roll],'scale':[s.x,s.y,s.z],'meshes':[c.static_mesh.get_path_name() for c in components if c.static_mesh]})
    result['actor_count']=len(actors);result['classes']=dict(classes);result['meshes']=dict(meshes)
    result['world_partition_related_actors']=[a.get_actor_label() for a in actors if 'WorldPartition' in a.get_class().get_name()]
    result['api']={n:hasattr(unreal,n) for n in ['EditorLevelUtils','HLODLayer','HierarchicalInstancedStaticMeshComponent','InstancedStaticMeshComponent','StaticMeshActor','FbxImportUI','AssetImportTask','StaticMeshEditorSubsystem']}
    result['actor_component_methods']=[n for n in dir(unreal.Actor) if 'component' in n.lower()]
    result['hism_methods']=[n for n in dir(unreal.HierarchicalInstancedStaticMeshComponent) if 'instance' in n.lower() or 'register' in n.lower()]
except Exception as error:
    import traceback
    result['error']=str(error);result['traceback']=traceback.format_exc()
finally:
    (out/'map_inspection.json').write_text(json.dumps(result,ensure_ascii=False,indent=2),encoding='utf8')
    unreal.log('CITY_INSPECTION_RESULT '+json.dumps({k:v for k,v in result.items() if k not in ('samples','meshes')},ensure_ascii=False))
