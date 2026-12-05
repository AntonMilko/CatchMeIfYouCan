"""Geometry-only comparison. Metres, upright Z, no scaling or reflection matching."""
import hashlib
import io
import math

import numpy as np

from box_measurements import hull2


def yaw(angle):
    c, s = math.cos(angle), math.sin(angle)
    return np.array([[c, -s, 0], [s, c, 0], [0, 0, 1.]])


def polygons(flat, vertex_count):
    flat = np.asarray(flat, dtype=np.int64)
    ids = np.where(flat < 0, -flat-1, flat)
    ends = np.flatnonzero(flat < 0)
    if not len(ends) or ends[-1] != len(flat)-1 or ids.min() < 0 or ids.max() >= vertex_count:
        raise ValueError('Invalid polygon indices')
    result, start = [], 0
    for end in ends:
        p = ids[start:end+1].tolist()
        start = end+1
        if len(p) < 3:
            raise ValueError('Polygon has fewer than three vertices')
        result.append(p)
    return result


def cycle_key(face):
    """Same polygon despite vertex numbering, starting corner or winding."""
    f = tuple(face)
    return min(f[i:]+f[:i] for f in (f, f[::-1]) for i in range(len(f)))


def canonicalize(vertices, faces, quantum=1e-6):
    """Numerical-exact fingerprint: 1 micrometre grid, same polygon connectivity.

    Input is already centred and yaw-aligned by the box measurement. Test the
    four possible axis directions; never merge scaled or mirrored buildings.
    """
    best = None
    for turn in range(4):
        r = yaw(turn*math.pi/2)
        v = vertices @ r.T
        q = np.round(v/quantum).astype('<i8')
        unique, inverse = np.unique(q, axis=0, return_inverse=True)
        mapped = sorted(cycle_key([int(inverse[i]) for i in face]) for face in faces)
        topology = np.array([i for face in mapped for i in (len(face), *face)], dtype='<i8')
        data = unique.tobytes() + b'|TOPOLOGY|' + topology.tobytes()
        if best is None or data < best[0]:
            best = (data, v, r)
    return hashlib.sha256(best[0]).hexdigest(), best[1], best[2]


def triangulate(vertices, faces):
    """Ear clipping, including concave polygons. Reject invalid/self-crossed faces."""
    triangles = []
    for face in faces:
        ids = list(face)
        if ids[0] == ids[-1]:
            ids.pop()
        if len(ids) < 3:
            raise ValueError('Degenerate polygon')
        if len(ids) == 3:
            triangles.append(ids)
            continue
        points = vertices[ids]
        normal = np.sum(np.cross(points, np.roll(points, -1, axis=0)), axis=0)
        projection_axes = [i for i in range(3) if i != int(np.argmax(np.abs(normal)))]
        xy = vertices[:, projection_axes]
        signed_area = np.sum(points[:, projection_axes[0]]*np.roll(points[:, projection_axes[1]], -1) -
                             points[:, projection_axes[1]]*np.roll(points[:, projection_axes[0]], -1))
        if abs(signed_area) < 1e-12:
            raise ValueError('Zero-area polygon')
        sign = 1 if signed_area > 0 else -1
        def cross(a, b, c):
            return (b[0]-a[0])*(c[1]-a[1])-(b[1]-a[1])*(c[0]-a[0])
        # Remove only collinear vertices in this face's triangulation.
        while len(ids) > 3:
            removed = False
            for j in range(len(ids)):
                a, b, c = (xy[ids[k % len(ids)]] for k in (j-1, j, j+1))
                if abs(cross(a, b, c)) < 1e-12:
                    ids.pop(j)
                    removed = True
                    break
            if not removed:
                break
        while len(ids) > 3:
            clipped = False
            for j in range(len(ids)):
                ia, ib, ic = (ids[k % len(ids)] for k in (j-1, j, j+1))
                a, b, c = xy[[ia, ib, ic]]
                if sign*cross(a, b, c) <= 1e-12:
                    continue
                contains = False
                for k in ids:
                    if k in (ia, ib, ic):
                        continue
                    p = xy[k]
                    if min(sign*cross(a,b,p), sign*cross(b,c,p), sign*cross(c,a,p)) >= -1e-12:
                        contains = True
                        break
                if not contains:
                    triangles.append([ia, ib, ic])
                    ids.pop(j)
                    clipped = True
                    break
            if not clipped:
                raise ValueError('Cannot triangulate polygon without guessing its interior')
        triangles.append(ids)
    result = vertices[np.asarray(triangles, dtype=np.int64)]
    areas = np.linalg.norm(np.cross(result[:,1]-result[:,0], result[:,2]-result[:,0]), axis=1)/2
    result = result[areas > 1e-12]
    if not len(result):
        raise ValueError('No nondegenerate surface triangles')
    return result


def features(vertices, triangles):
    hull = hull2(vertices[:, :2])
    diameter = 0.
    width = math.inf
    for i, point in enumerate(hull):
        diameter = max(diameter, float(np.max(np.linalg.norm(hull-point, axis=1))))
        edge = hull[(i+1) % len(hull)]-point
        normal = np.array([-edge[1], edge[0]])/max(np.linalg.norm(edge), 1e-12)
        width = min(width, float(np.ptp(hull @ normal)))
    area = float(np.sum(np.linalg.norm(np.cross(triangles[:,1]-triangles[:,0], triangles[:,2]-triangles[:,0]), axis=1)/2))
    return diameter, width, float(np.ptp(vertices[:,2])), area


def pack(vertices, triangles):
    buffer = io.BytesIO()
    np.savez_compressed(buffer, vertices=np.asarray(vertices, dtype='<f8'), triangles=np.asarray(triangles, dtype='<f8'))
    return buffer.getvalue()


def unpack(blob):
    with np.load(io.BytesIO(blob), allow_pickle=False) as arrays:
        return arrays['vertices'], arrays['triangles']


def sample_surface(vertices, triangles, count=96):
    """Deterministic area-weighted samples plus face centres and vertex samples.

    Finite sampling is NOT a continuous Hausdorff guarantee. Maximum errors are
    measured at these samples, which are preserved by deterministic generation.
    """
    areas = np.linalg.norm(np.cross(triangles[:,1]-triangles[:,0], triangles[:,2]-triangles[:,0]), axis=1)/2
    rng = np.random.default_rng(73129)
    tri = triangles[rng.choice(len(triangles), size=count, p=areas/areas.sum())]
    uv = rng.random((count,2))
    uv[uv.sum(axis=1)>1] = 1-uv[uv.sum(axis=1)>1]
    interior = tri[:,0]+uv[:,:1]*(tri[:,1]-tri[:,0])+uv[:,1:]*(tri[:,2]-tri[:,0])
    selected_vertices = vertices[np.linspace(0,len(vertices)-1,min(len(vertices),128)).astype(int)]
    centers = triangles[np.linspace(0,len(triangles)-1,min(len(triangles),48)).astype(int)].mean(axis=1)
    return np.concatenate((selected_vertices, centers, interior))


def closest_surface(points, triangles):
    """Exact nearest points on supplied triangles; bounded point/triangle batches."""
    output, distance = [], []
    for start in range(0,len(points),24):
        p = points[start:start+24]
        best = np.full(len(p), np.inf)
        best_points = np.zeros_like(p)
        for tstart in range(0,len(triangles),256):
            tri = triangles[tstart:tstart+256]
            a,b,c = tri[:,0],tri[:,1],tri[:,2]
            ab,ac = b-a,c-a
            normal = np.cross(ab,ac)
            ap = p[:,None,:]-a[None,:,:]
            signed = np.einsum('pti,ti->pt',ap,normal)/np.maximum(np.sum(normal*normal,axis=1),1e-30)
            projected = p[:,None,:]-signed[:,:,None]*normal[None,:,:]
            q = projected-a[None,:,:]
            aa=np.sum(ab*ab,axis=1);bb=np.sum(ab*ac,axis=1);cc=np.sum(ac*ac,axis=1)
            d=np.einsum('pti,ti->pt',q,ab);e=np.einsum('pti,ti->pt',q,ac)
            denominator=np.maximum(aa*cc-bb*bb,1e-30)
            u=(cc*d-bb*e)/denominator;v=(aa*e-bb*d)/denominator
            inside=(u>=-1e-10)&(v>=-1e-10)&(u+v<=1+1e-10)
            candidates=[projected]
            for x,y in ((a,b),(b,c),(c,a)):
                edge=y-x
                t=np.clip(np.einsum('pti,ti->pt',p[:,None,:]-x[None,:,:],edge)/np.maximum(np.sum(edge*edge,axis=1),1e-30),0,1)
                candidates.append(x[None,:,:]+t[:,:,None]*edge[None,:,:])
            nearest=np.stack(candidates,axis=2)
            ds=np.sum((nearest-p[:,None,None,:])**2,axis=3)
            ds[:,:,0]=np.where(inside,ds[:,:,0],np.inf)
            edge_choice=np.argmin(ds,axis=2)
            rows=np.arange(len(p))[:,None];cols=np.arange(len(tri))[None,:]
            local_points=nearest[rows,cols,edge_choice]
            local_distance=np.min(ds,axis=2)
            which=np.argmin(local_distance,axis=1)
            values=local_distance[np.arange(len(p)),which]
            improve=values<best
            best[improve]=values[improve]
            best_points[improve]=local_points[np.arange(len(p)),which][improve]
        distance.extend(np.sqrt(best))
        output.extend(best_points)
    return np.array(distance),np.asarray(output)


def align_yaw(source, target):
    a,b=source.mean(axis=0),target.mean(axis=0)
    x,y=source[:,:2]-a[:2],target[:,:2]-b[:2]
    angle=math.atan2(float(np.sum(x[:,0]*y[:,1]-x[:,1]*y[:,0])),float(np.sum(x*y)))
    r=yaw(angle)
    return r,b-a@r.T


def compare_surfaces(vertices_a, triangles_a, vertices_b, triangles_b, samples=96):
    """Four yaw starts, cloud ICP, then triangle-surface ICP and bidirectional errors.

    Return B-to-A rigid transform. No uniform/nonuniform scale or reflection.
    This numerical registration can have local minima; near pairs are proposals.
    """
    a=sample_surface(vertices_a,triangles_a,samples)
    b=sample_surface(vertices_b,triangles_b,samples)
    cloud_a=a[np.linspace(0,len(a)-1,min(80,len(a))).astype(int)]
    cloud_b=b[np.linspace(0,len(b)-1,min(80,len(b))).astype(int)]
    def evaluate(r,t):
        forward,_=closest_surface(b@r.T+t,triangles_a)
        backward,_=closest_surface((a-t)@r,triangles_b)
        d=np.concatenate((forward,backward))
        return {'max_m':float(max(d)), 'p95_m':float(np.quantile(d,.95)),
                'rms_m':float(np.sqrt(np.mean(d*d))),
                'sample_count':len(d),'rotation_b_to_a':r.tolist(),'translation_b_to_a_m':t.tolist(),
                'within':{str(x):float(np.mean(d<=x)) for x in (.01,.05,.1,.25,.5,1,2,3)}}
    # Never let sampled-cloud ICP spoil an already aligned exact surface match.
    # Different triangulations generate different cloud samples on the same surface.
    best=evaluate(np.eye(3),np.zeros(3))
    if best['max_m']<=1e-7:
        return best
    starts=[]
    for turn in range(4):
        r=yaw(turn*math.pi/2);t=np.zeros(3)
        for _ in range(10):
            moved=cloud_b@r.T+t
            ds=np.sum((moved[:,None,:]-cloud_a[None,:,:])**2,axis=2)
            target=cloud_a[np.argmin(ds,axis=1)]
            delta,shift=align_yaw(moved,target)
            r=delta@r;t=t@delta.T+shift
            if np.linalg.norm(shift)<1e-6 and abs(delta[1,0])<1e-7:
                break
        moved=cloud_b@r.T+t
        error=float(np.mean(np.min(np.sum((moved[:,None,:]-cloud_a[None,:,:])**2,axis=2),axis=1)))
        starts.append((error,r,t))
    for _,r,t in sorted(starts,key=lambda v:v[0])[:2]:
        for _ in range(5):
            moved=cloud_b@r.T+t
            _,target=closest_surface(moved,triangles_a)
            delta,shift=align_yaw(moved,target)
            r=delta@r;t=t@delta.T+shift
            if np.linalg.norm(shift)<1e-6 and abs(delta[1,0])<1e-7:
                break
        result=evaluate(r,t)
        if best is None or (result['max_m'],result['rms_m'])<(best['max_m'],best['rms_m']):
            best=result
    return best
