#pragma once

#include "Kismet/BlueprintFunctionLibrary.h"
#include "RoadSplineSurfaceLibrary.generated.h"

UCLASS()
class CATCHMEIFYOUCAN_API URoadSplineSurfaceLibrary : public UBlueprintFunctionLibrary
{
    GENERATED_BODY()

public:
    UFUNCTION(BlueprintCallable, Category="Road|Import")
    static FString AttachImportedRoadSurfaces(const FString& PlanPath);

    UFUNCTION(BlueprintCallable, Category="Road|Import")
    static FString InspectAttachedRoadSurfaces();
};
