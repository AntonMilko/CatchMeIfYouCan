#pragma once

#include "CoreMinimal.h"
#include "GameFramework/Actor.h"
#include "BusFlowManager.generated.h"

class ABusTrafficLight;
class USplineComponent;

USTRUCT(BlueprintType)
struct FBusStopPoint
{
	GENERATED_BODY()

	UPROPERTY(EditAnywhere, BlueprintReadWrite, Category = "Bus Flow", meta = (AllowedClasses = "/Game/MapBlueprints/BusStop/BP_BusStop.BP_BusStop_C"))
	TObjectPtr<AActor> Stop;

	UPROPERTY(EditAnywhere, BlueprintReadWrite, Category = "Bus Flow", meta = (ClampMin = "0", Units = "s"))
	float DwellSeconds = 5.0f;

	// Applied along the spline after projecting the stop location.
	UPROPERTY(EditAnywhere, BlueprintReadWrite, Category = "Bus Flow", meta = (Units = "cm"))
	float DistanceOffset = 0.0f;
};

USTRUCT(BlueprintType)
struct FBusTrafficLightPoint
{
	GENERATED_BODY()

	UPROPERTY(EditAnywhere, BlueprintReadWrite, Category = "Bus Flow")
	TObjectPtr<ABusTrafficLight> TrafficLight;

	// Negative values position the stopping point before the light.
	UPROPERTY(EditAnywhere, BlueprintReadWrite, Category = "Bus Flow", meta = (Units = "cm"))
	float DistanceOffset = -600.0f;
};

UCLASS()
class CATCHMEIFYOUCAN_API ABusFlowManager : public AActor
{
	GENERATED_BODY()

public:
	ABusFlowManager();
	virtual void Tick(float DeltaSeconds) override;

protected:
	virtual void BeginPlay() override;
	virtual void EndPlay(const EEndPlayReason::Type EndPlayReason) override;

	UPROPERTY(EditAnywhere, Category = "Bus Flow")
	bool bBusFlowEnabled = false;

	UPROPERTY(EditInstanceOnly, Category = "Bus Flow", meta = (EditCondition = "bBusFlowEnabled"))
	TObjectPtr<AActor> BusRoute;

	UPROPERTY(EditAnywhere, Category = "Bus Flow", meta = (EditCondition = "bBusFlowEnabled", ClampMin = "1", ClampMax = "32"))
	int32 BusCount = 1;

	UPROPERTY(EditAnywhere, Category = "Bus Flow", meta = (EditCondition = "bBusFlowEnabled", ClampMin = "100", Units = "cm"))
	float BusSpacing = 1800.0f;

	UPROPERTY(EditAnywhere, Category = "Bus Flow", meta = (EditCondition = "bBusFlowEnabled", ClampMin = "0", Units = "cm"))
	float StartDistance = 0.0f;

	UPROPERTY(EditAnywhere, Category = "Bus Flow", meta = (EditCondition = "bBusFlowEnabled", ClampMin = "1", Units = "cm/s"))
	float CruiseSpeed = 900.0f;

	// Corrects the orientation of the bus model relative to the spline.
	UPROPERTY(EditAnywhere, Category = "Bus Flow", meta = (EditCondition = "bBusFlowEnabled", Units = "deg"))
	float BusYawOffset = 0.0f;

	UPROPERTY(EditInstanceOnly, Category = "Bus Flow", meta = (EditCondition = "bBusFlowEnabled"))
	TArray<FBusStopPoint> BusStops;

	UPROPERTY(EditInstanceOnly, Category = "Bus Flow", meta = (EditCondition = "bBusFlowEnabled"))
	TArray<FBusTrafficLightPoint> TrafficLights;

private:
	struct FRoutePoint
	{
		float Distance = 0.0f;
		float DwellSeconds = 0.0f;
		TWeakObjectPtr<ABusTrafficLight> TrafficLight;
	};

	struct FBus
	{
		TWeakObjectPtr<AActor> Actor;
		float Distance = 0.0f;
		float Speed = 0.0f;
		float DwellRemaining = 0.0f;
		int32 NextPoint = 0;
		bool bHasServedStop = false;
		bool bSpawnedByManager = false;
	};

	void AdvanceBus(FBus& Bus, float DeltaSeconds, float ClearDistance);
	FTransform GetRouteTransform(float Distance) const;

	TWeakObjectPtr<USplineComponent> RouteSpline;
	TArray<FRoutePoint> RoutePoints;
	TArray<FBus> Buses;
	float RouteLength = 0.0f;
	float MinimumSpacing = 0.0f;
};
