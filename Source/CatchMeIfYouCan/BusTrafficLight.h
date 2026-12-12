#pragma once

#include "CoreMinimal.h"
#include "GameFramework/Actor.h"
#include "BusTrafficLight.generated.h"

class UMaterialInterface;

UENUM(BlueprintType)
enum class EBusTrafficPhase : uint8
{
	Green,
	Yellow,
	Red
};

UCLASS()
class CATCHMEIFYOUCAN_API ABusTrafficLight : public AActor
{
	GENERATED_BODY()

public:
	void StartCycle();

	UFUNCTION(BlueprintCallable, Category = "Traffic Light")
	void SetTrafficPhase(EBusTrafficPhase NewPhase);

	UFUNCTION(BlueprintPure, Category = "Traffic Light")
	EBusTrafficPhase GetTrafficPhase() const { return TrafficPhase; }

protected:
	virtual void BeginPlay() override;

	UPROPERTY(EditAnywhere, Category = "Traffic Light")
	bool bCycleWhenUsed = true;

	UPROPERTY(EditAnywhere, Category = "Traffic Light")
	EBusTrafficPhase InitialPhase = EBusTrafficPhase::Green;

	UPROPERTY(EditAnywhere, Category = "Traffic Light", meta = (ClampMin = "0.1", Units = "s"))
	float GreenSeconds = 12.0f;

	UPROPERTY(EditAnywhere, Category = "Traffic Light", meta = (ClampMin = "0.1", Units = "s"))
	float YellowSeconds = 2.0f;

	UPROPERTY(EditAnywhere, Category = "Traffic Light", meta = (ClampMin = "0.1", Units = "s"))
	float RedSeconds = 10.0f;

	UPROPERTY(EditDefaultsOnly, Category = "Traffic Light")
	TObjectPtr<UMaterialInterface> UnlitSignalMaterial;

private:
	void AdvancePhase();

	EBusTrafficPhase TrafficPhase = EBusTrafficPhase::Green;
	FTimerHandle PhaseTimer;
	bool bCycling = false;
};
