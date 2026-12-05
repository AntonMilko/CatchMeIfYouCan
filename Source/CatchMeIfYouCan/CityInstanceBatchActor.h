#pragma once
#include "CoreMinimal.h"
#include "GameFramework/Actor.h"
#include "CityInstanceBatchActor.generated.h"

class UHierarchicalInstancedStaticMeshComponent;

/** One spatial batch of a shared mesh, with no per-building Actors or Tick. */
UCLASS()
class CATCHMEIFYOUCAN_API ACityInstanceBatchActor : public AActor
{
    GENERATED_BODY()
public:
    ACityInstanceBatchActor();
    UPROPERTY(VisibleAnywhere, BlueprintReadOnly, Category="City")
    TObjectPtr<UHierarchicalInstancedStaticMeshComponent> Instances;
    UPROPERTY(VisibleAnywhere, Category="City") FString SourceCell;
#if WITH_EDITORONLY_DATA
    /** Stable source-building identity for every local instance, including modular parts. */
    UPROPERTY(VisibleAnywhere,Category="City|Building identity") TArray<FName> BuildingIds;
    UPROPERTY() bool bBuildingIdsInitialized=false;
#endif
};
