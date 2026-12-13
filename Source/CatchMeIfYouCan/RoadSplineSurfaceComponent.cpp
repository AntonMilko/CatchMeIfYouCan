#include "RoadSplineSurfaceComponent.h"

#include "Components/SplineComponent.h"
#include "Engine/StaticMesh.h"
#include "GameFramework/Actor.h"

URoadSplineSurfaceComponent::URoadSplineSurfaceComponent()
{
    SetMobility(EComponentMobility::Static);
    SetCollisionEnabled(ECollisionEnabled::NoCollision);
    SetCanEverAffectNavigation(false);
    SetGenerateOverlapEvents(false);
}

void URoadSplineSurfaceComponent::OnRegister()
{
    Super::OnRegister();
    ObservedSpline = Cast<USplineComponent>(GetAttachParent());
    if (USplineComponent* Spline = ObservedSpline.Get())
    {
        Spline->GetOnSplineUpdated().AddUObject(this, &ThisClass::OnParentSplineUpdated);
    }
}

void URoadSplineSurfaceComponent::OnUnregister()
{
    if (USplineComponent* Spline = ObservedSpline.Get())
    {
        Spline->GetOnSplineUpdated().RemoveAll(this);
    }
    ObservedSpline.Reset();
    Super::OnUnregister();
}

void URoadSplineSurfaceComponent::OnParentSplineUpdated()
{
#if WITH_EDITOR
    if (GetWorld() && !GetWorld()->IsGameWorld())
    {
        Modify();
    }
#endif
    RebuildFromSpline();
}

void URoadSplineSurfaceComponent::RebuildFromSpline()
{
    const USplineComponent* Spline = Cast<USplineComponent>(GetAttachParent());
    const UStaticMesh* Mesh = GetStaticMesh();
    ClearInstances();
    if (!Spline || !Mesh || !GetOwner() || (!bTileAtMeshLength && RoadWidth <= 0.0))
    {
        return;
    }

    const FBox MeshBounds = Mesh->GetBoundingBox();
    const double MeshLength = MeshBounds.Max.Y - MeshBounds.Min.Y;
    if (MeshLength <= UE_SMALL_NUMBER)
    {
        return;
    }

    TSet<int32> SpecialSegments;
    if (bFillsUnmarkedSegments)
    {
        TInlineComponentArray<URoadSplineSurfaceComponent*> Surfaces(GetOwner());
        for (const URoadSplineSurfaceComponent* Surface : Surfaces)
        {
            if (!Surface->bFillsUnmarkedSegments && Surface->GetAttachParent() == Spline && Surface->GetStaticMesh())
            {
                for (int32 Index : Surface->SegmentIndices)
                {
                    SpecialSegments.Add(Index);
                }
            }
        }
    }

    constexpr double StreetMeshWidth = 330.249;
    constexpr double JoinOverlap = 22.0;
    constexpr double CurvedPieceLength = 500.0;
    constexpr ESplineCoordinateSpace::Type Space = ESplineCoordinateSpace::Local;
    const int32 NumSegments = Spline->GetNumberOfSplineSegments();
    TArray<FTransform> InstancesToAdd;
    for (int32 Segment = 0; Segment < NumSegments; ++Segment)
    {
        const bool bRender = bFillsUnmarkedSegments ? !SpecialSegments.Contains(Segment) : SegmentIndices.Contains(Segment);
        if (!bRender)
        {
            continue;
        }

        const ESplinePointType::Type Type = Spline->GetSplinePointType(Segment);
        const double StartDistance = Spline->GetDistanceAlongSplineAtSplinePoint(Segment);
        const double EndDistance = Segment + 1 == NumSegments
            ? Spline->GetSplineLength() : Spline->GetDistanceAlongSplineAtSplinePoint(Segment + 1);
        if (Type == ESplinePointType::Constant)
        {
            continue;
        }
        const bool bLinear = Type == ESplinePointType::Linear;
        const double SegmentLength = EndDistance - StartDistance;
        const int32 Pieces = bTileAtMeshLength
            ? FMath::Clamp(FMath::RoundToInt(SegmentLength / MeshLength), 1, 256)
            : bLinear ? 1 : FMath::Clamp(FMath::CeilToInt(SegmentLength / CurvedPieceLength), 1, 256);
        const FVector SegmentStart = Spline->GetLocationAtSplinePoint(Segment, Space);
        const FVector SegmentEnd = Spline->GetLocationAtSplinePoint((Segment + 1) % Spline->GetNumberOfSplinePoints(), Space);
        FVector Start = SegmentStart;
        for (int32 Piece = 0; Piece < Pieces; ++Piece)
        {
            const double Alpha = (Piece + 1.0) / Pieces;
            const FVector End = bLinear
                ? FMath::Lerp(SegmentStart, SegmentEnd, Alpha)
                : Spline->GetLocationAtDistanceAlongSpline(FMath::Lerp(StartDistance, EndDistance, Alpha), Space);
            const FVector Delta = End - Start;
            const double Length = Delta.Length();
            if (Length >= 3.0)
            {
                const double Overlap = bTileAtMeshLength ? 0.0 : JoinOverlap;
                const double StartOverlap = Segment > 0 || Piece > 0 || Spline->IsClosedLoop() ? Overlap : 0.0;
                const double EndOverlap = Segment + 1 < NumSegments || Piece + 1 < Pieces || Spline->IsClosedLoop() ? Overlap : 0.0;
                const FVector Direction = Delta / Length;
                const FQuat Rotation = FRotationMatrix::MakeFromYZ(Direction, FVector::UpVector).ToQuat();
                const FVector Scale(bTileAtMeshLength ? 1.0 : RoadWidth / StreetMeshWidth,
                    (Length + StartOverlap + EndOverlap) / MeshLength, 1.0);
                const double PivotOffset = bTileAtMeshLength ? MeshBounds.GetCenter().Y * Scale.Y : 0.0;
                const FVector Location = (Start + End) * 0.5 + Direction * ((EndOverlap - StartOverlap) * 0.5 - PivotOffset);
                InstancesToAdd.Emplace(Rotation, Location, Scale);
            }
            Start = End;
        }
    }
    AddInstances(InstancesToAdd, false, false, false);
}

#if WITH_EDITOR
void URoadSplineSurfaceComponent::PostEditChangeProperty(FPropertyChangedEvent& Event)
{
    Super::PostEditChangeProperty(Event);
    if (AActor* Owner = GetOwner())
    {
        TInlineComponentArray<URoadSplineSurfaceComponent*> Surfaces(Owner);
        for (URoadSplineSurfaceComponent* Surface : Surfaces)
        {
            if (Surface->GetAttachParent() == GetAttachParent())
            {
                Surface->RebuildFromSpline();
            }
        }
    }
}

void URoadSplineSurfaceComponent::PostEditUndo()
{
    Super::PostEditUndo();
    RebuildFromSpline();
}
#endif
