#pragma once
#include "CoreMinimal.h"
#include "Kismet/BlueprintFunctionLibrary.h"
#include "CityTerrainLibrary.generated.h"
UCLASS()
class CATCHMEIFYOUCAN_API UCityTerrainLibrary : public UBlueprintFunctionLibrary
{
    GENERATED_BODY()
public:
    UFUNCTION(BlueprintCallable,Category="City|Terrain")
    static FString ApplyTerrain(const FString& ManifestFile);
};
