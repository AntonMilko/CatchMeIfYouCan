#pragma once
#include "CoreMinimal.h"
#include "GameFramework/Actor.h"
#include "Kismet/BlueprintFunctionLibrary.h"
#include "CityBuildingMaterialLibrary.generated.h"
class UMaterialInterface;
class ACityInstanceBatchActor;

/** Editor ledger is saved with the level; material variants themselves are normal runtime HISM actors. */
UCLASS()
class CATCHMEIFYOUCAN_API ACityBuildingMaterialState : public AActor
{
    GENERATED_BODY()
public:
    ACityBuildingMaterialState();
#if WITH_EDITORONLY_DATA
    UPROPERTY() TMap<FName,TSoftObjectPtr<UMaterialInterface>> Overrides;
#endif
};
UCLASS()
class CATCHMEIFYOUCAN_API UCityBuildingMaterialLibrary : public UBlueprintFunctionLibrary
{
    GENERATED_BODY()
public:
    UFUNCTION(BlueprintCallable,Category="City|Building materials")
    static FString InitializeBuildingIds(const FString& SourceIndexFile,bool bReapplyOverrides=true);
    UFUNCTION(BlueprintCallable,Category="City|Building materials")
    static FString ApplyBuildingMaterial(ACityInstanceBatchActor* Actor,int32 InstanceIndex,UMaterialInterface* Material);
    UFUNCTION(BlueprintCallable,Category="City|Building materials")
    static FString DescribeBuilding(const FString& BuildingId);
};

#if WITH_EDITOR
void RegisterCityMaterialInput();
void UnregisterCityMaterialInput();
#endif
