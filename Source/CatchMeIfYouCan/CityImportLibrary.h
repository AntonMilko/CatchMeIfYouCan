#pragma once
#include "CoreMinimal.h"
#include "Kismet/BlueprintFunctionLibrary.h"
#include "CityImportLibrary.generated.h"

UCLASS()
class CATCHMEIFYOUCAN_API UCityImportLibrary : public UBlueprintFunctionLibrary
{
    GENERATED_BODY()
public:
    /** Editor-only import of a prevalidated Rust manifest into the current map. */
    UFUNCTION(BlueprintCallable, Category="City|Import")
    static FString ImportManifest(const FString& ManifestFile);
    UFUNCTION(BlueprintCallable, Category="City|Import")
    static FString InspectCurrentWorld();
};
