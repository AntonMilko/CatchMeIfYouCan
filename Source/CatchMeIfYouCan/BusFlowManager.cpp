#include "BusFlowManager.h"

#include "Algo/BinarySearch.h"
#include "BusTrafficLight.h"
#include "Components/ChildActorComponent.h"
#include "Components/SplineComponent.h"
#include "Engine/World.h"

ABusFlowManager::ABusFlowManager()
{
	PrimaryActorTick.bCanEverTick = true;
	PrimaryActorTick.bStartWithTickEnabled = false;
}

void ABusFlowManager::BeginPlay()
{
	Super::BeginPlay();
	if (!bBusFlowEnabled)
	{
		return;
	}

	USplineComponent* Spline = IsValid(BusRoute) ? BusRoute->FindComponentByClass<USplineComponent>() : nullptr;
	UChildActorComponent* BusComponent = FindComponentByClass<UChildActorComponent>();
	AActor* FirstBus = BusComponent ? BusComponent->GetChildActor() : nullptr;
	if (!Spline || Spline->GetSplineLength() <= UE_KINDA_SMALL_NUMBER || !IsValid(FirstBus))
	{
		UE_LOG(LogTemp, Warning, TEXT("%s: Bus Flow needs a route spline with positive length and a child bus."), *GetName());
		return;
	}

	RouteSpline = Spline;
	RouteLength = Spline->GetSplineLength();
	MinimumSpacing = FMath::Max(100.0f, BusSpacing);

	const auto GetPointDistance = [Spline, this](const AActor& Marker, float Offset)
	{
		const float Distance = Spline->GetDistanceAlongSplineAtLocation(Marker.GetActorLocation(),
			ESplineCoordinateSpace::World) + Offset;
		return FMath::Clamp(Distance, 0.0f, RouteLength);
	};

	for (const FBusStopPoint& Stop : BusStops)
	{
		if (IsValid(Stop.Stop) && Stop.DwellSeconds > 0.0f)
		{
			RoutePoints.Add({GetPointDistance(*Stop.Stop, Stop.DistanceOffset), Stop.DwellSeconds, nullptr});
		}
	}
	for (const FBusTrafficLightPoint& Light : TrafficLights)
	{
		if (IsValid(Light.TrafficLight))
		{
			RoutePoints.Add({GetPointDistance(*Light.TrafficLight, Light.DistanceOffset), 0.0f, Light.TrafficLight.Get()});
			Light.TrafficLight->StartCycle();
		}
	}
	RoutePoints.StableSort([](const FRoutePoint& A, const FRoutePoint& B)
	{
		return A.Distance < B.Distance;
	});

	// Reserve room for the line to move even when the route is at capacity.
	const int32 Capacity = FMath::FloorToInt(FMath::Min(32.0f, RouteLength / (MinimumSpacing + 200.0f)));
	const int32 Count = FMath::Clamp(BusCount, 1, FMath::Max(1, Capacity));
	const float InitialSpacing = RouteLength / Count;
	const float FirstDistance = FMath::Fmod(FMath::Max(0.0f, StartDistance), RouteLength);
	FActorSpawnParameters SpawnParameters;
	SpawnParameters.Owner = this;
	SpawnParameters.SpawnCollisionHandlingOverride = ESpawnActorCollisionHandlingMethod::AlwaysSpawn;
	for (int32 Index = 0; Index < Count; ++Index)
	{
		const float Distance = FMath::Fmod(FirstDistance + Index * InitialSpacing, RouteLength);
		const FTransform Transform = GetRouteTransform(Distance);
		AActor* Bus = Index == 0 ? FirstBus
			: GetWorld()->SpawnActor<AActor>(FirstBus->GetClass(), Transform, SpawnParameters);
		if (IsValid(Bus))
		{
			Bus->SetActorLocationAndRotation(Transform.GetLocation(), Transform.GetRotation(), false, nullptr,
				ETeleportType::TeleportPhysics);

			FBus& State = Buses.AddDefaulted_GetRef();
			State.Actor = Bus;
			State.Distance = Distance;
			State.NextPoint = Algo::LowerBoundBy(RoutePoints, Distance, &FRoutePoint::Distance);
			State.bSpawnedByManager = Index != 0;
		}
	}

	SetActorTickEnabled(!Buses.IsEmpty());
}

void ABusFlowManager::Tick(float DeltaSeconds)
{
	Super::Tick(DeltaSeconds);
	Buses.RemoveAll([](const FBus& Bus) { return !Bus.Actor.IsValid(); });
	if (!RouteSpline.IsValid() || Buses.IsEmpty())
	{
		SetActorTickEnabled(false);
		return;
	}

	// The buses remain in the same cyclic order. Use their positions at the start of the tick.
	float DistanceAtStart[32];
	for (int32 Index = 0; Index < Buses.Num(); ++Index)
	{
		DistanceAtStart[Index] = Buses[Index].Distance;
	}
	for (int32 Index = 0; Index < Buses.Num(); ++Index)
	{
		float ClearDistance = RouteLength;
		if (Buses.Num() > 1)
		{
			float Gap = DistanceAtStart[(Index + 1) % Buses.Num()] - DistanceAtStart[Index];
			if (Gap < 0.0f)
			{
				Gap += RouteLength;
			}
			ClearDistance = FMath::Max(0.0f, Gap - MinimumSpacing);
		}
		AdvanceBus(Buses[Index], DeltaSeconds, ClearDistance);
	}
}

void ABusFlowManager::AdvanceBus(FBus& Bus, float DeltaSeconds, float ClearDistance)
{
	AActor* Actor = Bus.Actor.Get();
	if (!Actor)
	{
		return;
	}

	if (Bus.DwellRemaining > 0.0f)
	{
		Bus.DwellRemaining = FMath::Max(0.0f, Bus.DwellRemaining - DeltaSeconds);
		return;
	}

	float Target = RouteLength;
	bool bMustStop = false;
	while (RoutePoints.IsValidIndex(Bus.NextPoint))
	{
		const FRoutePoint& Point = RoutePoints[Bus.NextPoint];
		const ABusTrafficLight* Light = Point.TrafficLight.Get();
		const bool bSignalBlocks = Light && Light->GetTrafficPhase() != EBusTrafficPhase::Green;
		const bool bStopDue = Point.DwellSeconds > 0.0f && !Bus.bHasServedStop;
		if (Bus.Distance < Point.Distance)
		{
			Target = Point.Distance;
			bMustStop = bStopDue || bSignalBlocks;
			break;
		}
		if (bSignalBlocks || bStopDue)
		{
			Bus.Speed = 0.0f;
			if (bStopDue)
			{
				Bus.DwellRemaining = Point.DwellSeconds;
				Bus.bHasServedStop = true;
			}
			return;
		}
		++Bus.NextPoint;
		Bus.bHasServedStop = false;
	}

	if (ClearDistance <= 0.0f)
	{
		Bus.Speed = 0.0f;
		return;
	}

	constexpr float Acceleration = 180.0f;
	const float MaxAdvance = FMath::Min(ClearDistance, Target - Bus.Distance);
	Bus.Speed = FMath::Min(FMath::Max(1.0f, CruiseSpeed), Bus.Speed + Acceleration * DeltaSeconds);
	if (MaxAdvance > 0.0f)
	{
		const float BrakingDistance = bMustStop ? MaxAdvance : ClearDistance;
		Bus.Speed = FMath::Min(Bus.Speed, FMath::Sqrt(2.0f * Acceleration * BrakingDistance));
		Bus.Distance = FMath::Min(Target, Bus.Distance + FMath::Min(MaxAdvance, Bus.Speed * DeltaSeconds));
	}
	else
	{
		// At the terminus the next run starts at distance zero, including any marker there.
		Bus.Distance = 0.0f;
		Bus.NextPoint = 0;
	}

	const FTransform Transform = GetRouteTransform(Bus.Distance);
	Actor->SetActorLocationAndRotation(Transform.GetLocation(), Transform.GetRotation(), false, nullptr,
		ETeleportType::TeleportPhysics);
}

FTransform ABusFlowManager::GetRouteTransform(float Distance) const
{
	FTransform Transform = RouteSpline->GetTransformAtDistanceAlongSpline(Distance, ESplineCoordinateSpace::World);
	Transform.ConcatenateRotation(FRotator(0.0f, BusYawOffset, 0.0f).Quaternion());
	return Transform;
}

void ABusFlowManager::EndPlay(const EEndPlayReason::Type EndPlayReason)
{
	for (const FBus& Bus : Buses)
	{
		if (AActor* Actor = Bus.Actor.Get(); Bus.bSpawnedByManager && Actor)
		{
			Actor->Destroy();
		}
	}
	Buses.Reset();
	Super::EndPlay(EndPlayReason);
}
