#include "CityInstanceBatchActor.h"
#include "Components/HierarchicalInstancedStaticMeshComponent.h"

ACityInstanceBatchActor::ACityInstanceBatchActor()
{
    PrimaryActorTick.bCanEverTick = false;
    Instances = CreateDefaultSubobject<UHierarchicalInstancedStaticMeshComponent>(TEXT("CityInstances"));
    SetRootComponent(Instances);
    Instances->SetMobility(EComponentMobility::Static);
    Instances->SetCollisionEnabled(ECollisionEnabled::NoCollision);
    Instances->SetCanEverAffectNavigation(false);
    Instances->SetGenerateOverlapEvents(false);
    Instances->InstanceStartCullDistance = 120000;
    Instances->InstanceEndCullDistance = 150000;
    Instances->bCastDynamicShadow = false;
#if WITH_EDITOR
    Instances->bHasPerInstanceHitProxies=true;
#endif
}
