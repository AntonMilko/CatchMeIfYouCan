#pragma once

#include "Components/InstancedStaticMeshComponent.h"
#include "RoadSplineSurfaceComponent.generated.h"

class USplineComponent;

/** Renders a set of intervals on its parent spline using a single mesh. */
UCLASS(ClassGroup=(Road), meta=(BlueprintSpawnableComponent))
class CATCHMEIFYOUCAN_API URoadSplineSurfaceComponent : public UInstancedStaticMeshComponent
{
    GENERATED_BODY()

public:
    URoadSplineSurfaceComponent();

    UPROPERTY(EditAnywhere, Category="Road")
    TArray<int32> SegmentIndices;

    UPROPERTY(EditAnywhere, Category="Road", meta=(ClampMin="1.0", Units="cm"))
    double RoadWidth = 600.0;

    // The ordinary street surface fills intervals without a special mesh.
    UPROPERTY(EditAnywhere, Category="Road")
    bool bFillsUnmarkedSegments = false;

    // Repeat short track meshes at their native width and approximately their native length.
    UPROPERTY(EditAnywhere, Category="Road")
    bool bTileAtMeshLength = false;

    UFUNCTION(BlueprintCallable, Category="Road")
    void RebuildFromSpline();

protected:
    virtual void OnRegister() override;
    virtual void OnUnregister() override;

#if WITH_EDITOR
    virtual void PostEditChangeProperty(FPropertyChangedEvent& Event) override;
    virtual void PostEditUndo() override;
#endif

private:
    TWeakObjectPtr<USplineComponent> ObservedSpline;
    void OnParentSplineUpdated();
};
