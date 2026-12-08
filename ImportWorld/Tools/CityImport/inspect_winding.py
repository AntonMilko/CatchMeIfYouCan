"""Read-only comparison against the engine's stock cube."""
import json
from pathlib import Path
import unreal
result={}
for name,path in [('engine','/Engine/BasicShapes/Cube'),('generated','/Game/ThirdPerson/CityGenerated/SPB_Test/SM_box')]:
    mesh=unreal.load_asset(path)
    vertices,indices,normals,uvs,tangents=unreal.ProceduralMeshLibrary.get_section_from_static_mesh(mesh,0,0)
    entries=[]
    for i in range(0,len(indices),3):
        a,b,c=[vertices[j] for j in indices[i:i+3]]
        normal=normals[indices[i]]
        u=b-a;v=c-a
        cross=unreal.Vector(u.y*v.z-u.z*v.y,u.z*v.x-u.x*v.z,u.x*v.y-u.y*v.x)
        dot=cross.x*normal.x+cross.y*normal.y+cross.z*normal.z
        entries.append({'cross_dot_normal':dot,'positions':[[p.x,p.y,p.z]for p in (a,b,c)],'normal':[normal.x,normal.y,normal.z]})
    result[name]=entries
(Path(unreal.Paths.project_dir())/'ImportWorld/Results/CityImport/winding.json').write_text(json.dumps(result,indent=2),encoding='utf8')
