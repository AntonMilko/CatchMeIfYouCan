#pragma once

#include "CoreMinimal.h"
#include "Kismet/BlueprintFunctionLibrary.h"
#include "RailwayPlacementLibrary.generated.h"

UCLASS()
class RAILWAYPLACEMENTEDITOR_API URailwayPlacementLibrary : public UBlueprintFunctionLibrary
{
    GENERATED_BODY()

public:
    UFUNCTION(BlueprintCallable, Category="Railway|Placement")
    static TArray<double> SampleLandscapeHeights(const TArray<FVector>& Positions);

    UFUNCTION(BlueprintCallable, Category="Railway|Placement")
    static FString BuildTerrainAccess(const FString& ManifestFile);
};

