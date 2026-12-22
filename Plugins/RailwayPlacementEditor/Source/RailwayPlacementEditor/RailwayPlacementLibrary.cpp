#include "RailwayPlacementLibrary.h"

#if WITH_EDITOR
#include "Editor.h"
#include "EngineUtils.h"
#include "Engine/StaticMesh.h"
#include "Engine/StaticMeshActor.h"
#include "Components/StaticMeshComponent.h"
#include "Landscape.h"
#include "LandscapeInfo.h"
#include "LandscapeEdit.h"
#include "LandscapeEditLayer.h"
#include "LandscapeDataAccess.h"
#include "Materials/Material.h"
#include "Materials/MaterialExpressionLandscapeVisibilityMask.h"
#include "AssetRegistry/AssetRegistryModule.h"
#include "MeshDescription.h"
#include "StaticMeshAttributes.h"
#include "PhysicsEngine/BodySetup.h"
#include "Misc/FileHelper.h"
#include "Misc/PackageName.h"
#include "UObject/SavePackage.h"
#include "Json.h"

namespace
{
constexpr double MissingHeight = -1.e20;

struct FTerrainTile
{
    ALandscapeProxy* Proxy = nullptr;
    FBox Bounds{ForceInit};
};

UWorld* EditorWorld()
{
    return GEditor ? GEditor->GetEditorWorldContext().World() : nullptr;
}

TArray<FTerrainTile> TerrainTiles(UWorld* World)
{
    TArray<FTerrainTile> Result;
    for (TActorIterator<ALandscapeProxy> It(World); It; ++It)
    {
        Result.Add({*It, It->GetComponentsBoundingBox(true)});
    }
    return Result;
}

TOptional<float> TerrainHeight(const TArray<FTerrainTile>& Tiles, const FVector& Position)
{
    for (const FTerrainTile& Tile : Tiles)
    {
        if (Position.X >= Tile.Bounds.Min.X && Position.X <= Tile.Bounds.Max.X &&
            Position.Y >= Tile.Bounds.Min.Y && Position.Y <= Tile.Bounds.Max.Y)
        {
            TOptional<float> Height = Tile.Proxy->GetHeightAtLocation(Position);
            if (Height.IsSet()) return Height;
        }
    }
    return {};
}

struct FOpening
{
    FVector2D A, B;
    double Radius = 0;
};

double DistanceToOpening(const FVector2D& P, const FOpening& Opening)
{
    const FVector2D D = Opening.B - Opening.A;
    const double Denominator = D.SizeSquared();
    const double T = Denominator > UE_SMALL_NUMBER
        ? FMath::Clamp(FVector2D::DotProduct(P - Opening.A, D) / Denominator, 0.0, 1.0) : 0.0;
    return FVector2D::Distance(P, Opening.A + T * D);
}

bool IntersectsOpening(const FVector2D& Min, const FVector2D& Max, const FOpening& Opening)
{
    const FVector2D Center = (Min + Max) * 0.5;
    return DistanceToOpening(Center, Opening) <= Opening.Radius + (Max - Min).Size() * 0.5;
}

using FTriangle = TStaticArray<FVector, 3>;

bool SaveAsset(UObject* Asset)
{
    UPackage* Package = Asset->GetOutermost();
    Package->MarkPackageDirty();
    FSavePackageArgs Save;
    Save.TopLevelFlags = RF_Public | RF_Standalone;
    return UPackage::SavePackage(Package, Asset,
        *FPackageName::LongPackageNameToFilename(Package->GetName(), FPackageName::GetAssetPackageExtension()), Save);
}

UMaterialInterface* CreateHoleMaterial(ALandscapeProxy* Proxy, const FString& Root)
{
    UMaterialInterface* Original = Proxy->GetLandscapeMaterial();
    UMaterial* BaseMaterial = Cast<UMaterial>(Original);
    if (!BaseMaterial) return nullptr;
    const FString Name = TEXT("M_Hole_") + Proxy->GetName();
    const FString Path = Root / Name;
    UPackage* Package = CreatePackage(*Path);
    Package->FullyLoad();
    UMaterial* Hole = FindObject<UMaterial>(Package, *Name);
    if (!Hole)
    {
        Hole = DuplicateObject<UMaterial>(BaseMaterial, Package, *Name);
        Hole->SetFlags(RF_Public | RF_Standalone | RF_Transactional);
        Hole->PreEditChange(nullptr);
        Hole->BlendMode = BLEND_Masked;
        UMaterialExpressionLandscapeVisibilityMask* Visibility = NewObject<UMaterialExpressionLandscapeVisibilityMask>(Hole);
        Hole->GetExpressionCollection().AddExpression(Visibility);
        Hole->GetEditorOnlyData()->OpacityMask.Expression = Visibility;
        Hole->PostEditChange();
        FAssetRegistryModule::AssetCreated(Hole);
        if (!SaveAsset(Hole)) return nullptr;
    }
    return Hole;
}

UStaticMesh* BuildMesh(const FString& Path, UMaterialInterface* Material, const FVector& Origin, const TArray<FTriangle>& Triangles)
{
    if (!Material || Triangles.IsEmpty()) return nullptr;
    const FString Name = FPackageName::GetLongPackageAssetName(Path);
    UPackage* Package = CreatePackage(*Path);
    Package->FullyLoad();
    UStaticMesh* Mesh = FindObject<UStaticMesh>(Package, *Name);
    const bool bNew = Mesh == nullptr;
    if (bNew) Mesh = NewObject<UStaticMesh>(Package, *Name, RF_Public | RF_Standalone | RF_Transactional);

    FMeshDescription Description;
    FStaticMeshAttributes Attributes(Description);
    Attributes.Register();
    auto Positions = Attributes.GetVertexPositions();
    auto Normals = Attributes.GetVertexInstanceNormals();
    auto Tangents = Attributes.GetVertexInstanceTangents();
    auto Signs = Attributes.GetVertexInstanceBinormalSigns();
    auto UVs = Attributes.GetVertexInstanceUVs();
    UVs.SetNumChannels(1);
    const FPolygonGroupID Group = Description.CreatePolygonGroup();
    Attributes.GetPolygonGroupMaterialSlotNames()[Group] = TEXT("RailwayGround");
    for (const FTriangle& Triangle : Triangles)
    {
        const FVector3f A(Triangle[0] - Origin), B(Triangle[1] - Origin), C(Triangle[2] - Origin);
        const FVector3f Normal = FVector3f::CrossProduct(B - A, C - A).GetSafeNormal();
        if (Normal.IsNearlyZero()) continue;
        const FVector3f Tangent = (B - A).GetSafeNormal();
        TArray<FVertexInstanceID> Corners;
        for (const FVector3f& Point : {A, C, B})
        {
            const FVertexID Vertex = Description.CreateVertex();
            Positions[Vertex] = Point;
            const FVertexInstanceID Instance = Description.CreateVertexInstance(Vertex);
            Normals[Instance] = Normal;
            Tangents[Instance] = Tangent;
            Signs[Instance] = 1.f;
            UVs.Set(Instance, 0, FVector2f(Point.X, Point.Y) / 100.f);
            Corners.Add(Instance);
        }
        Description.CreatePolygon(Group, Corners);
    }
    if (Description.Polygons().Num() == 0) return nullptr;
    Mesh->SetNumSourceModels(1);
    Mesh->GetStaticMaterials().Reset();
    Mesh->GetStaticMaterials().Add(FStaticMaterial(Material, TEXT("RailwayGround")));
    auto& Settings = Mesh->GetSourceModel(0).BuildSettings;
    Settings.bRecomputeNormals = false;
    Settings.bRecomputeTangents = true;
    Settings.bGenerateLightmapUVs = false;
    Mesh->CreateMeshDescription(0, MoveTemp(Description));
    Mesh->CommitMeshDescription(0);
    Mesh->Build(false);
    Mesh->CreateBodySetup();
    Mesh->GetBodySetup()->CollisionTraceFlag = CTF_UseComplexAsSimple;
    Mesh->GetBodySetup()->InvalidatePhysicsData();
    Mesh->GetBodySetup()->CreatePhysicsMeshes();
    if (bNew) FAssetRegistryModule::AssetCreated(Mesh);
    return SaveAsset(Mesh) ? Mesh : nullptr;
}

bool SpawnGround(UWorld* World, const FString& Path, UMaterialInterface* Material,
    const FVector& Origin, const TArray<FTriangle>& Triangles)
{
    if (Triangles.IsEmpty()) return true;
    UStaticMesh* Mesh = BuildMesh(Path, Material, Origin, Triangles);
    if (!Mesh) return false;
    const FString Label = FPackageName::GetLongPackageAssetName(Path);
    AStaticMeshActor* Actor = World->SpawnActor<AStaticMeshActor>(Origin, FRotator::ZeroRotator);
    if (!Actor) return false;
    Actor->SetActorLabel(Label);
    Actor->SetFolderPath(TEXT("Railway Stations/Terrain Access"));
    Actor->Tags.AddUnique(TEXT("RailwayPlacementTerrain"));
    UStaticMeshComponent* Component = Actor->GetStaticMeshComponent();
    Component->SetStaticMesh(Mesh);
    Component->SetMobility(EComponentMobility::Static);
    Component->SetCollisionProfileName(TEXT("BlockAll"));
    Actor->MarkPackageDirty();
    return true;
}

bool CutLandscape(UWorld* World, ALandscapeProxy* Proxy, const FString& Root,
    const TArray<FOpening>& Openings, int32& NumCells, int32& NumPatches)
{
    ULandscapeInfo* Info = Proxy->GetLandscapeInfo();
    FIntRect Extent;
    if (!Info || !Info->GetLandscapeExtent(Proxy, Extent)) return false;
    const FTransform Transform = Proxy->LandscapeActorToWorld();
    const FVector Scale = Transform.GetScale3D().GetAbs();
    const FBox Bounds = Proxy->GetComponentsBoundingBox(true);
    TSet<FIntPoint> CutCells;
    TArray<FOpening> LocalOpenings;
    for (const FOpening& Opening : Openings)
    {
        if (FMath::Max(Opening.A.X, Opening.B.X) + Opening.Radius < Bounds.Min.X ||
            FMath::Min(Opening.A.X, Opening.B.X) - Opening.Radius > Bounds.Max.X ||
            FMath::Max(Opening.A.Y, Opening.B.Y) + Opening.Radius < Bounds.Min.Y ||
            FMath::Min(Opening.A.Y, Opening.B.Y) - Opening.Radius > Bounds.Max.Y) continue;
        const FVector A = Transform.InverseTransformPosition(FVector(Opening.A, 0));
        const FVector B = Transform.InverseTransformPosition(FVector(Opening.B, 0));
        const int32 MinX = FMath::Max(Extent.Min.X, FMath::FloorToInt(FMath::Min(A.X, B.X) - Opening.Radius / Scale.X));
        const int32 MinY = FMath::Max(Extent.Min.Y, FMath::FloorToInt(FMath::Min(A.Y, B.Y) - Opening.Radius / Scale.Y));
        const int32 MaxX = FMath::Min(Extent.Max.X - 1, FMath::FloorToInt(FMath::Max(A.X, B.X) + Opening.Radius / Scale.X));
        const int32 MaxY = FMath::Min(Extent.Max.Y - 1, FMath::FloorToInt(FMath::Max(A.Y, B.Y) + Opening.Radius / Scale.Y));
        for (int32 Y = MinY; Y <= MaxY; ++Y)
            for (int32 X = MinX; X <= MaxX; ++X)
            {
                const FVector P = Transform.TransformPosition(FVector(X, Y, 0));
                const FVector Q = Transform.TransformPosition(FVector(X + 1, Y + 1, 0));
                if (IntersectsOpening(FVector2D(P), FVector2D(Q), Opening)) CutCells.Add(FIntPoint(X, Y));
            }
        LocalOpenings.Add(Opening);
    }
    if (CutCells.IsEmpty()) return true;

    // The visibility map has the landscape's coarse vertex resolution. Replace the affected
    // surface and its edge cells with meshes that retain the original terrain and precise openings.
    TSet<FIntPoint> CoverCells;
    for (const FIntPoint& Cell : CutCells)
        for (int32 DY = -1; DY <= 1; ++DY)
            for (int32 DX = -1; DX <= 1; ++DX)
            {
                const FIntPoint C = Cell + FIntPoint(DX, DY);
                if (C.X >= Extent.Min.X && C.X < Extent.Max.X && C.Y >= Extent.Min.Y && C.Y < Extent.Max.Y)
                    CoverCells.Add(C);
            }

    UMaterialInterface* Original = Proxy->GetLandscapeMaterial();
    FLandscapeEditDataInterface HeightEdit(Info);
    TMap<FIntPoint, uint16> VertexHeights;
    auto HeightVertex = [&](const FIntPoint& Key)
    {
        if (const uint16* Existing = VertexHeights.Find(Key)) return *Existing;
        uint16 Value = 32768;
        HeightEdit.GetHeightDataFast(Key.X, Key.Y, Key.X, Key.Y, &Value, 0);
        VertexHeights.Add(Key, Value);
        return Value;
    };
    auto HeightAt = [&](double GridX, double GridY, const FIntPoint& Cell)
    {
        const double U = FMath::Clamp(GridX - Cell.X, 0.0, 1.0);
        const double V = FMath::Clamp(GridY - Cell.Y, 0.0, 1.0);
        const double H00 = LandscapeDataAccess::GetLocalHeight(HeightVertex(Cell));
        const double H10 = LandscapeDataAccess::GetLocalHeight(HeightVertex(Cell + FIntPoint(1, 0)));
        const double H01 = LandscapeDataAccess::GetLocalHeight(HeightVertex(Cell + FIntPoint(0, 1)));
        const double H11 = LandscapeDataAccess::GetLocalHeight(HeightVertex(Cell + FIntPoint(1, 1)));
        const FVector OriginalPoint = Transform.TransformPosition(FVector(GridX, GridY,
            FMath::Lerp(FMath::Lerp(H00, H10, U), FMath::Lerp(H01, H11, U), V)));
        // Prefer the actual pre-cut collision height, including the real landscape triangle diagonal.
        FVector Point = OriginalPoint;
        if (const TOptional<float> Z = Proxy->GetHeightAtLocation(Point); Z.IsSet()) Point.Z = Z.GetValue();
        Point.Z += 0.5; // Avoid coplanar overlap at the boundary of the visibility mask.
        return Point;
    };

    TSet<FIntPoint> Remaining = CoverCells;
    while (!Remaining.IsEmpty())
    {
        const FIntPoint Start = *Remaining.CreateConstIterator();
        TArray<FIntPoint> Cluster{Start};
        Remaining.Remove(Start);
        for (int32 I = 0; I < Cluster.Num(); ++I)
        {
            const FIntPoint Cell = Cluster[I];
            for (int32 DY = -1; DY <= 1; ++DY)
                for (int32 DX = -1; DX <= 1; ++DX)
                {
                    const FIntPoint Next = Cell + FIntPoint(DX, DY);
                    if (Remaining.Remove(Next) > 0) Cluster.Add(Next);
                }
        }
        FIntPoint Key = Start;
        TArray<FTriangle> Triangles;
        for (const FIntPoint& Cell : Cluster)
        {
            Key.X = FMath::Min(Key.X, Cell.X);
            Key.Y = FMath::Min(Key.Y, Cell.Y);
            TFunction<void(double, double, double, double)> Subdivide;
            Subdivide = [&](double X0, double Y0, double X1, double Y1)
            {
                const FVector P = Transform.TransformPosition(FVector(X0, Y0, 0));
                const FVector Q = Transform.TransformPosition(FVector(X1, Y1, 0));
                const FVector2D Min(P), Max(Q), Center = (Min + Max) * 0.5;
                const double HalfDiagonal = (Max - Min).Size() * 0.5;
                bool bOverlaps = false;
                for (const FOpening& Opening : LocalOpenings)
                {
                    const double D = DistanceToOpening(Center, Opening);
                    if (D + HalfDiagonal <= Opening.Radius) return;
                    bOverlaps |= D <= Opening.Radius + HalfDiagonal;
                }
                if (bOverlaps)
                {
                    if (HalfDiagonal < 35.0) return;
                    const double MX = (X0 + X1) / 2, MY = (Y0 + Y1) / 2;
                    Subdivide(X0, Y0, MX, MY); Subdivide(MX, Y0, X1, MY);
                    Subdivide(X0, MY, MX, Y1); Subdivide(MX, MY, X1, Y1);
                    return;
                }
                const FVector A = HeightAt(X0, Y0, Cell), B = HeightAt(X1, Y0, Cell);
                const FVector C = HeightAt(X1, Y1, Cell), D = HeightAt(X0, Y1, Cell);
                Triangles.Add({A, B, C}); Triangles.Add({A, C, D});
            };
            Subdivide(Cell.X, Cell.Y, Cell.X + 1, Cell.Y + 1);
        }
        const FString Name = FString::Printf(TEXT("SM_TerrainAccess_%s_%d_%d"), *Proxy->GetName(), Key.X, Key.Y).Replace(TEXT("-"), TEXT("m"));
        const FVector Origin = Transform.TransformPosition(FVector(Key.X, Key.Y, 0));
        if (!SpawnGround(World, Root / Name, Original, Origin, Triangles)) return false;
        ++NumPatches;
    }
    HeightEdit.Flush();

    UMaterialInterface* Hole = CreateHoleMaterial(Proxy, Root);
    if (!Hole) return false;
    Proxy->Modify();
    FProperty* HoleProperty = FindFProperty<FProperty>(ALandscapeProxy::StaticClass(), GET_MEMBER_NAME_CHECKED(ALandscapeProxy, LandscapeHoleMaterial));
    Proxy->PreEditChange(HoleProperty);
    Proxy->LandscapeHoleMaterial = Hole;
    FPropertyChangedEvent Changed(HoleProperty);
    Proxy->PostEditChangeProperty(Changed);
    ALandscape* Landscape = Proxy->GetLandscapeActor();
    FGuid PreviousLayer;
    FGuid EditingLayer;
    if (Landscape && Landscape->GetLayersConst().Num() > 0)
    {
        PreviousLayer = Landscape->GetEditingLayer();
        const FName LayerName(TEXT("Railway Tunnel Entrances"));
        const FLandscapeLayer* Layer = Landscape->GetLayerConst(LayerName);
        if (!Layer)
        {
            const int32 Index = Landscape->CreateLayer(LayerName);
            if (Index == INDEX_NONE) return false;
            Layer = Landscape->GetLayerConst(Index);
        }
        if (!Layer || !Layer->EditLayer) return false;
        EditingLayer = Layer->EditLayer->GetGuid();
        Landscape->SetEditingLayer(EditingLayer);
    }
    TAlphamapAccessor<false> Accessor(Info, ALandscapeProxy::VisibilityLayer);
    if (EditingLayer.IsValid()) Accessor.SetEditLayer(EditingLayer);
    TMap<int32, TArray<int32>> Rows;
    for (const FIntPoint& Cell : CutCells) Rows.FindOrAdd(Cell.Y).Add(Cell.X);
    for (auto& Pair : Rows)
    {
        Pair.Value.Sort();
        for (int32 I = 0; I < Pair.Value.Num();)
        {
            const int32 Start = Pair.Value[I];
            int32 End = Start;
            while (++I < Pair.Value.Num() && Pair.Value[I] == End + 1) ++End;
            // Set the four corners of each affected quad, preserving any other authored visibility data.
            TArray<uint8> Weights;
            Weights.Init(255, (End - Start + 2) * 2);
            Accessor.SetData(Start, Pair.Key, End + 1, Pair.Key + 1, Weights.GetData(), ELandscapeLayerPaintingRestriction::None);
        }
    }
    Accessor.Flush();
    if (Landscape && EditingLayer.IsValid())
    {
        Landscape->SetEditingLayer(PreviousLayer);
        Landscape->RequestLayersContentUpdateForceAll();
        Landscape->ForceUpdateLayersContent();
    }
    Proxy->RecreateCollisionComponents();
    Proxy->MarkPackageDirty();
    NumCells += CutCells.Num();
    return true;
}
}
#endif

TArray<double> URailwayPlacementLibrary::SampleLandscapeHeights(const TArray<FVector>& Positions)
{
    TArray<double> Result;
    Result.Reserve(Positions.Num());
#if WITH_EDITOR
    if (UWorld* World = EditorWorld())
    {
        const TArray<FTerrainTile> Tiles = TerrainTiles(World);
        for (const FVector& Position : Positions)
        {
            const TOptional<float> Height = TerrainHeight(Tiles, Position);
            Result.Add(Height.IsSet() ? Height.GetValue() : MissingHeight);
        }
        return Result;
    }
#endif
    Result.Init(-1.e20, Positions.Num());
    return Result;
}

FString URailwayPlacementLibrary::BuildTerrainAccess(const FString& ManifestFile)
{
#if WITH_EDITOR
    UWorld* World = EditorWorld();
    if (!World) return TEXT("ERROR: No editor world");
    FString Text;
    TSharedPtr<FJsonObject> Data;
    if (!FFileHelper::LoadFileToString(Text, *ManifestFile) ||
        !FJsonSerializer::Deserialize(TJsonReaderFactory<>::Create(Text), Data)) return TEXT("ERROR: Invalid access manifest");
    const FString City = Data->GetStringField(TEXT("city"));
    if (World->GetOutermost()->GetName() != TEXT("/Game/ThirdPerson/Maps/") + City) return TEXT("ERROR: Wrong map");
    const FString Root = TEXT("/Game/ThirdPerson/CityGenerated/RailwayAccess/") + City.Replace(TEXT("-"), TEXT("_"));
    TArray<FOpening> Openings;
    for (const auto& Value : Data->GetArrayField(TEXT("openings")))
    {
        const auto Entry = Value->AsObject();
        const auto& A = Entry->GetArrayField(TEXT("a"));
        const auto& B = Entry->GetArrayField(TEXT("b"));
        Openings.Add({FVector2D(A[0]->AsNumber(), A[1]->AsNumber()), FVector2D(B[0]->AsNumber(), B[1]->AsNumber()), Entry->GetNumberField(TEXT("radius"))});
    }
    int32 NumCells = 0, NumPatches = 0, NumPads = 0;
    for (const FTerrainTile& Tile : TerrainTiles(World))
        if (!CutLandscape(World, Tile.Proxy, Root, Openings, NumCells, NumPatches))
            return TEXT("ERROR: Landscape visibility or patch failed for ") + Tile.Proxy->GetName();

    UMaterialInterface* PadMaterial = LoadObject<UMaterialInterface>(nullptr, TEXT("/Game/MapBlueprints/RailwayStation/Old/Material.Material"));
    for (const auto& Value : Data->GetArrayField(TEXT("pads")))
    {
        const auto Entry = Value->AsObject();
        const auto& Origin = Entry->GetArrayField(TEXT("origin"));
        TArray<FTriangle> Triangles;
        for (const auto& Tri : Entry->GetArrayField(TEXT("triangles")))
        {
            FTriangle Points;
            for (int32 I = 0; I < 3; ++I)
            {
                const auto& P = Tri->AsArray()[I]->AsArray();
                Points[I] = FVector(P[0]->AsNumber(), P[1]->AsNumber(), P[2]->AsNumber());
            }
            Triangles.Add(Points);
        }
        if (!SpawnGround(World, Root / (TEXT("SM_LocalTerrain_") + Entry->GetStringField(TEXT("id"))), PadMaterial,
            FVector(Origin[0]->AsNumber(), Origin[1]->AsNumber(), Origin[2]->AsNumber()), Triangles))
            return TEXT("ERROR: Local terrain patch failed");
        if (!Triangles.IsEmpty()) ++NumPads;
    }
    World->MarkPackageDirty();
    return FString::Printf(TEXT("OK: %d landscape cells, %d terrain patches, %d local terrain pads"), NumCells, NumPatches, NumPads);
#else
    return TEXT("ERROR: Editor only");
#endif
}
