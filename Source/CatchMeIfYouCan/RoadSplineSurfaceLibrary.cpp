#include "RoadSplineSurfaceLibrary.h"

#if WITH_EDITOR
#include "RoadSplineSurfaceComponent.h"

#include "Components/HierarchicalInstancedStaticMeshComponent.h"
#include "Components/SplineComponent.h"
#include "Dom/JsonObject.h"
#include "Editor.h"
#include "Engine/StaticMesh.h"
#include "EngineUtils.h"
#include "Misc/FileHelper.h"
#include "Serialization/JsonSerializer.h"

namespace
{
const FName ImportedRoadTag(TEXT("OSM_StreetSplines"));
constexpr const TCHAR* SourceIdPrefix = TEXT("OSM_WAY_");
constexpr const TCHAR* MeshPaths[] = {
    TEXT("/Game/MapMesh/Road/Street/Default/Street.Street"),
    TEXT("/Game/MapMesh/Road/Street/WithBusStop/Street_with_bus_stop.Street_with_bus_stop"),
    TEXT("/Game/MapMesh/Road/Street/WithPedestrianCrossing/Street_with_pedestrian_crossing.Street_with_pedestrian_crossing")
};
constexpr const TCHAR* ComponentNames[] = {
    TEXT("Street"), TEXT("Street_with_bus_stop"), TEXT("Street_with_pedestrian_crossing")
};
constexpr int32 VariantCount = UE_ARRAY_COUNT(MeshPaths);

struct FRoadEdge
{
    int64 Way;
    FInt64Point Start;
    FInt64Point End;

    bool operator==(const FRoadEdge& Other) const
    {
        return Way == Other.Way && Start == Other.Start && End == Other.End;
    }

    friend uint32 GetTypeHash(const FRoadEdge& Edge)
    {
        return HashCombineFast(GetTypeHash(Edge.Way), HashCombineFast(GetTypeHash(Edge.Start), GetTypeHash(Edge.End)));
    }
};

struct FEdgeSurface
{
    int32 Variant;
    double Width;
};

struct FRoadAttachment
{
    USplineComponent* Spline = nullptr;
    double Width = 0.0;
    TArray<int32> SpecialSegments[VariantCount];
};

FInt64Point ToPlanPoint(double X, double Y)
{
    return FInt64Point(FMath::RoundToInt64(X * 100.0), FMath::RoundToInt64(Y * 100.0));
}

FInt64Point GetPlanPoint(const USplineComponent& Spline, int32 Index)
{
    const FVector Position = Spline.GetLocationAtSplinePoint(Index, ESplineCoordinateSpace::World);
    return ToPlanPoint(Position.X, Position.Y);
}

bool ReadRoadPlan(const FString& Path, UWorld& World, TMap<FRoadEdge, FEdgeSurface>& Edges)
{
    FString Text;
    TSharedPtr<FJsonObject> Root;
    if (!FFileHelper::LoadFileToString(Text, *Path)
        || !FJsonSerializer::Deserialize(TJsonReaderFactory<>::Create(Text), Root) || !Root)
    {
        return false;
    }

    FString MapName;
    const TArray<TSharedPtr<FJsonValue>>* Roads = nullptr;
    if (!Root->TryGetStringField(TEXT("map"), MapName) || MapName != World.GetName()
        || !Root->TryGetArrayField(TEXT("roads"), Roads))
    {
        return false;
    }

    for (const TSharedPtr<FJsonValue>& RowValue : *Roads)
    {
        const auto& Row = RowValue->AsArray();
        if (Row.Num() != 4)
        {
            return false;
        }
        const int64 Way = static_cast<int64>(Row[0]->AsNumber());
        const double Width = Row[2]->AsNumber();
        if (Way <= 0 || !FMath::IsFinite(Width) || Width <= 0)
        {
            return false;
        }
        for (const TSharedPtr<FJsonValue>& SpanValue : Row[3]->AsArray())
        {
            const auto& Span = SpanValue->AsArray();
            if (Span.Num() != 2)
            {
                return false;
            }
            const FString Kind = Span[0]->AsString();
            int32 Variant;
            if (Kind == TEXT("street"))
            {
                Variant = 0;
            }
            else if (Kind == TEXT("bus"))
            {
                Variant = 1;
            }
            else if (Kind == TEXT("crossing") || Kind == TEXT("junction"))
            {
                Variant = 2;
            }
            else
            {
                return false;
            }

            TOptional<FInt64Point> Previous;
            for (const TSharedPtr<FJsonValue>& PointValue : Span[1]->AsArray())
            {
                const auto& Point = PointValue->AsArray();
                if (Point.Num() != 2)
                {
                    return false;
                }
                const auto Position = ToPlanPoint(Point[0]->AsNumber(), Point[1]->AsNumber());
                if (Previous.IsSet() && Previous.GetValue() != Position)
                {
                    const FRoadEdge Key{Way, Previous.GetValue(), Position};
                    if (const FEdgeSurface* Existing = Edges.Find(Key);
                        Existing && (Existing->Variant != Variant || Existing->Width != Width))
                    {
                        return false;
                    }
                    Edges.Add(Key, {Variant, Width});
                }
                Previous = Position;
            }
        }
    }
    return !Edges.IsEmpty();
}

int64 GetSourceWay(const AActor& Actor)
{
    for (FName Tag : Actor.Tags)
    {
        const FString Name = Tag.ToString();
        if (Name.StartsWith(SourceIdPrefix))
        {
            return FCString::Atoi64(*Name + FCString::Strlen(SourceIdPrefix));
        }
    }
    return 0;
}

int32 GetMeshVariant(const UStaticMesh* Mesh)
{
    if (Mesh)
    {
        const FString PackagePath = Mesh->GetPathName();
        for (int32 Index = 0; Index < VariantCount; ++Index)
        {
            if (PackagePath == MeshPaths[Index])
            {
                return Index;
            }
        }
    }
    return INDEX_NONE;
}

UWorld* GetEditorWorld()
{
    return GEditor ? GEditor->GetEditorWorldContext().World() : nullptr;
}

FString Inspect(UWorld& World)
{
    int32 Splines = 0;
    int32 LegacyActors = 0;
    int32 InstanceCounts[VariantCount] = {};
    for (TActorIterator<AActor> It(&World); It; ++It)
    {
        AActor* Actor = *It;
        if (!Actor->ActorHasTag(ImportedRoadTag))
        {
            continue;
        }
        USplineComponent* Spline = Actor->FindComponentByClass<USplineComponent>();
        if (!Spline)
        {
            ++LegacyActors;
            continue;
        }
        TInlineComponentArray<URoadSplineSurfaceComponent*> Surfaces(Actor);
        if (Surfaces.IsEmpty())
        {
            return FString::Printf(TEXT("ERROR: Unbound road spline %s"), *Actor->GetActorLabel());
        }
        int32 NumInstances = 0;
        for (const auto* Surface : Surfaces)
        {
            const int32 Index = GetMeshVariant(Surface->GetStaticMesh());
            if (Index == INDEX_NONE || Surface->GetAttachParent() != Spline)
            {
                return FString::Printf(TEXT("ERROR: Invalid road surface on %s"), *Actor->GetActorLabel());
            }
            NumInstances += Surface->GetInstanceCount();
            InstanceCounts[Index] += Surface->GetInstanceCount();
        }
        if (NumInstances < Spline->GetNumberOfSplineSegments())
        {
            return FString::Printf(TEXT("ERROR: Missing surface intervals on %s"), *Actor->GetActorLabel());
        }
        ++Splines;
    }

    return FString::Printf(TEXT("{\"splines\":%d,\"legacy_actors\":%d,\"Street\":%d,\"Street_with_bus_stop\":%d,\"Street_with_pedestrian_crossing\":%d}"),
        Splines, LegacyActors, InstanceCounts[0], InstanceCounts[1], InstanceCounts[2]);
}
}
#endif

FString URoadSplineSurfaceLibrary::AttachImportedRoadSurfaces(const FString& PlanPath)
{
#if WITH_EDITOR
    UWorld* World = GetEditorWorld();
    TMap<FRoadEdge, FEdgeSurface> Edges;
    if (!World || !ReadRoadPlan(PlanPath, *World, Edges))
    {
        return TEXT("ERROR: Road plan does not match the current world.");
    }

    UStaticMesh* Meshes[VariantCount];
    for (int32 Index = 0; Index < VariantCount; ++Index)
    {
        Meshes[Index] = LoadObject<UStaticMesh>(nullptr, MeshPaths[Index]);
        if (!Meshes[Index])
        {
            return TEXT("ERROR: Required road mesh is missing.");
        }
    }

    TArray<AActor*> LegacyActors;
    TArray<FRoadAttachment> Attachments;
    int32 PlanCounts[VariantCount] = {};
    int32 LegacyCounts[VariantCount] = {};
    for (TActorIterator<AActor> It(World); It; ++It)
    {
        AActor* Actor = *It;
        if (!Actor->ActorHasTag(ImportedRoadTag))
        {
            continue;
        }
        USplineComponent* Spline = Actor->FindComponentByClass<USplineComponent>();
        if (!Spline)
        {
            const auto* Legacy = Actor->FindComponentByClass<UHierarchicalInstancedStaticMeshComponent>();
            const int32 Variant = Legacy ? GetMeshVariant(Legacy->GetStaticMesh()) : INDEX_NONE;
            if (Variant == INDEX_NONE || Actor->GetFolderPath() != FName(TEXT("Road Splines/Surfaces")))
            {
                return FString::Printf(TEXT("ERROR: Unknown tagged actor %s"), *Actor->GetActorLabel());
            }
            LegacyCounts[Variant] += Legacy->GetInstanceCount();
            LegacyActors.Add(Actor);
            continue;
        }

        if (Actor->FindComponentByClass<URoadSplineSurfaceComponent>())
        {
            return TEXT("ERROR: Road surface components already exist in this world.");
        }
        const int64 Way = GetSourceWay(*Actor);
        const int32 Segments = Spline->GetNumberOfSplineSegments();
        if (!Way || Segments <= 0 || Spline->IsClosedLoop())
        {
            return FString::Printf(TEXT("ERROR: Invalid imported spline on %s"), *Actor->GetActorLabel());
        }
        FRoadAttachment& Attachment = Attachments.AddDefaulted_GetRef();
        Attachment.Spline = Spline;
        FInt64Point Start = GetPlanPoint(*Spline, 0);
        for (int32 Segment = 0; Segment < Segments; ++Segment)
        {
            const FInt64Point End = GetPlanPoint(*Spline, Segment + 1);
            const FEdgeSurface* Surface = Edges.Find({Way, Start, End});
            if (!Surface || (Segment && Attachment.Width != Surface->Width))
            {
                return FString::Printf(TEXT("ERROR: Unmatched road interval %d on %s"), Segment, *Actor->GetActorLabel());
            }
            Attachment.Width = Surface->Width;
            if (Surface->Variant != 0)
            {
                Attachment.SpecialSegments[Surface->Variant].Add(Segment);
            }
            ++PlanCounts[Surface->Variant];
            Start = End;
        }
    }

    if (Attachments.IsEmpty() || LegacyActors.IsEmpty())
    {
        return TEXT("ERROR: This world has no separate imported road surfaces to migrate.");
    }
    for (int32 Index = 0; Index < VariantCount; ++Index)
    {
        if (PlanCounts[Index] != LegacyCounts[Index])
        {
            return FString::Printf(TEXT("ERROR: %s road surface count differs (%d in spline plan, %d on map)"),
                ComponentNames[Index], PlanCounts[Index], LegacyCounts[Index]);
        }
    }

    int32 BuiltCounts[VariantCount] = {};
    for (const FRoadAttachment& Attachment : Attachments)
    {
        USplineComponent* Spline = Attachment.Spline;
        AActor* Actor = Spline->GetOwner();
        // Create the ordinary surface last so it can fill the complement of the marked intervals.
        for (int32 Index = VariantCount - 1; Index >= 0; --Index)
        {
            if (Index && Attachment.SpecialSegments[Index].IsEmpty())
            {
                continue;
            }
            const FName ComponentName = MakeUniqueObjectName(Actor, URoadSplineSurfaceComponent::StaticClass(), ComponentNames[Index]);
            auto* Component = NewObject<URoadSplineSurfaceComponent>(Actor, ComponentName, RF_Transactional);
            Component->SetStaticMesh(Meshes[Index]);
            Component->SetMobility(Spline->Mobility);
            Component->RoadWidth = Attachment.Width;
            Component->SegmentIndices = Attachment.SpecialSegments[Index];
            Component->bFillsUnmarkedSegments = Index == 0;
            Component->SetupAttachment(Spline);
            Actor->AddInstanceComponent(Component);
            Component->OnComponentCreated();
            Component->RegisterComponent();
            Component->RebuildFromSpline();
            BuiltCounts[Index] += Component->GetInstanceCount();
        }
    }

    for (int32 Index = 0; Index < VariantCount; ++Index)
    {
        if (BuiltCounts[Index] != LegacyCounts[Index])
        {
            return FString::Printf(TEXT("ERROR: %s rebuilt instance count differs (%d rebuilt, %d original)"),
                ComponentNames[Index], BuiltCounts[Index], LegacyCounts[Index]);
        }
    }
    for (AActor* Actor : LegacyActors)
    {
        if (!World->EditorDestroyActor(Actor, false))
        {
            return TEXT("ERROR: The old road surface actor could not be removed.");
        }
    }
    World->MarkPackageDirty();
    return Inspect(*World);
#else
    return TEXT("ERROR: Road import requires the Unreal Editor.");
#endif
}

FString URoadSplineSurfaceLibrary::InspectAttachedRoadSurfaces()
{
#if WITH_EDITOR
    if (UWorld* World = GetEditorWorld())
    {
        return Inspect(*World);
    }
#endif
    return TEXT("ERROR: No editor world is available.");
}
