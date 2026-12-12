#include "BusTrafficLight.h"

#include "Components/StaticMeshComponent.h"
#include "Engine/StaticMesh.h"
#include "Materials/MaterialInterface.h"
#include "TimerManager.h"

void ABusTrafficLight::BeginPlay()
{
	Super::BeginPlay();
	if (!bCycling)
	{
		SetTrafficPhase(InitialPhase);
	}
}

void ABusTrafficLight::StartCycle()
{
	if (bCycleWhenUsed && !bCycling)
	{
		bCycling = true;
		SetTrafficPhase(HasActorBegunPlay() ? TrafficPhase : InitialPhase);
	}
}

void ABusTrafficLight::SetTrafficPhase(EBusTrafficPhase NewPhase)
{
	TrafficPhase = NewPhase;

	// BP_LightTrafic has separate emissive lens meshes for each aspect.
	static const FName LensMeshes[] = {
		TEXT("Trafic_lights_GreenLight"),
		TEXT("Trafic_lights_YellowLight"),
		TEXT("Trafic_lights_RedLight"),
		TEXT("Trafic_lights_PedGreenLight"),
		TEXT("Trafic_lights_PedRedLight")
	};
	const bool Lit[] = {
		NewPhase == EBusTrafficPhase::Green,
		NewPhase == EBusTrafficPhase::Yellow,
		NewPhase == EBusTrafficPhase::Red,
		NewPhase == EBusTrafficPhase::Red,
		NewPhase != EBusTrafficPhase::Red
	};

	if (UnlitSignalMaterial)
	{
		TInlineComponentArray<UStaticMeshComponent*> Lenses(this);
		for (UStaticMeshComponent* Lens : Lenses)
		{
			const UStaticMesh* Mesh = Lens->GetStaticMesh();
			if (!Mesh)
			{
				continue;
			}
			for (int32 Index = 0; Index < UE_ARRAY_COUNT(LensMeshes); ++Index)
			{
				if (Mesh->GetFName() == LensMeshes[Index])
				{
					Lens->SetMaterial(0, Lit[Index] ? Mesh->GetMaterial(0) : UnlitSignalMaterial.Get());
					break;
				}
			}
		}
	}

	if (bCycling)
	{
		const float Seconds = NewPhase == EBusTrafficPhase::Green ? GreenSeconds
			: (NewPhase == EBusTrafficPhase::Yellow ? YellowSeconds : RedSeconds);
		GetWorldTimerManager().SetTimer(PhaseTimer, this, &ABusTrafficLight::AdvancePhase,
			FMath::Max(0.1f, Seconds), false);
	}
}

void ABusTrafficLight::AdvancePhase()
{
	switch (TrafficPhase)
	{
	case EBusTrafficPhase::Green:
		SetTrafficPhase(EBusTrafficPhase::Yellow);
		break;
	case EBusTrafficPhase::Yellow:
		SetTrafficPhase(EBusTrafficPhase::Red);
		break;
	case EBusTrafficPhase::Red:
		SetTrafficPhase(EBusTrafficPhase::Green);
		break;
	}
}
