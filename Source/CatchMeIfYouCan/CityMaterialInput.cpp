#include "CityBuildingMaterialLibrary.h"
#if WITH_EDITOR
#include "CityInstanceBatchActor.h"
#include "Components/InstancedStaticMeshComponent.h"
#include "Editor.h"
#include "LevelEditorViewport.h"
#include "Slate/SceneViewport.h"
#include "Framework/Application/IInputProcessor.h"
#include "Framework/Application/SlateApplication.h"
#include "DragAndDrop/AssetDragDropOp.h"
#include "Materials/MaterialInterface.h"
#include "Widgets/Notifications/SNotificationList.h"
#include "Framework/Notifications/NotificationManager.h"
#include "InputCoreTypes.h"

class FCityMaterialInput final : public IInputProcessor
{
public:
    virtual void Tick(float,FSlateApplication&,TSharedRef<ICursor>)override{}
    virtual bool HandleMouseButtonUpEvent(FSlateApplication& App,const FPointerEvent& Event)override
    {
        UE_LOG(LogTemp,Verbose,TEXT("CITY_INPUT mouse_up %s pos=%s drag=%d"),*Event.GetEffectingButton().ToString(),*Event.GetScreenSpacePosition().ToString(),App.IsDragDropping());
        if(Event.GetEffectingButton()!=EKeys::LeftMouseButton)return false;
        const auto Drag=App.GetDragDroppingContent();
        if(!Drag.IsValid()||!Drag->IsOfType<FAssetDragDropOp>())return false;
        auto Assets=StaticCastSharedPtr<FAssetDragDropOp>(Drag);
        if(Assets->GetAssets().Num()!=1)return false;
        auto* Material=Cast<UMaterialInterface>(Assets->GetAssets()[0].GetAsset());if(!Material)return false;
        auto* Client=GCurrentLevelEditingViewportClient;if(!Client||!Client->Viewport)return false;
        for(auto* Candidate:GEditor->GetLevelViewportClients())
        {
            if(!Candidate||!Candidate->Viewport)continue;
            auto* V=static_cast<FSceneViewport*>(Candidate->Viewport);
            const auto& G=V->GetCachedGeometry();const auto P=G.AbsoluteToLocal(Event.GetScreenSpacePosition());const auto S=G.GetLocalSize();
            if(P.X>=0&&P.Y>=0&&P.X<S.X&&P.Y<S.Y){Client=Candidate;break;}
        }
        auto* Viewport=static_cast<FSceneViewport*>(Client->Viewport);
        const FGeometry& Geometry=Viewport->GetCachedGeometry();
        FVector2D Local=Geometry.AbsoluteToLocal(Event.GetScreenSpacePosition());FVector2D Size=Geometry.GetLocalSize();FIntPoint Pixels=Viewport->GetSizeXY();
        if(Pixels.X<=0||Pixels.Y<=0)return false;
        if(Local.X<0||Local.Y<0||Local.X>=Size.X||Local.Y>=Size.Y||Size.X<=0||Size.Y<=0)return false;
        auto* Proxy=Viewport->GetHitProxy(FMath::Clamp(FMath::FloorToInt(Local.X*Pixels.X/Size.X),0,Pixels.X-1),FMath::Clamp(FMath::FloorToInt(Local.Y*Pixels.Y/Size.Y),0,Pixels.Y-1));
        UE_LOG(LogTemp,Verbose,TEXT("CITY_INPUT material=%s local=%s size=%s pixels=%s proxy_instance=%d"),*Material->GetName(),*Local.ToString(),*Size.ToString(),*Pixels.ToString(),Proxy&&Proxy->IsA(HInstancedStaticMeshInstance::StaticGetType()));
        if(!Proxy||!Proxy->IsA(HInstancedStaticMeshInstance::StaticGetType()))return false;
        auto* Hit=static_cast<HInstancedStaticMeshInstance*>(Proxy);
        auto* Actor=Cast<ACityInstanceBatchActor>(Hit->Component->GetOwner());if(!Actor)return false;
        const int32 Index=Hit->InstanceIndex;
        // Consume before the engine's normal drop path can repaint the entire batch.
        App.CancelDragDrop();
        const FString Result=UCityBuildingMaterialLibrary::ApplyBuildingMaterial(Actor,Index,Material);
        FNotificationInfo Info(FText::FromString(Result));Info.ExpireDuration=5;Info.bUseLargeFont=false;
        auto Notice=FSlateNotificationManager::Get().AddNotification(Info);
        if(Notice.IsValid())Notice->SetCompletionState(Result.StartsWith(TEXT("OK:"))?SNotificationItem::CS_Success:SNotificationItem::CS_Fail);
        UE_LOG(LogTemp,Display,TEXT("CITY_BUILDING_MATERIAL %s"),*Result);
        return true;
    }
};
static TSharedPtr<FCityMaterialInput> CityInput;
void RegisterCityMaterialInput()
{
    if(!IsRunningCommandlet()&&FSlateApplication::IsInitialized()&&!CityInput.IsValid())
    {CityInput=MakeShared<FCityMaterialInput>();const bool Registered=FSlateApplication::Get().RegisterInputPreProcessor(CityInput,0);UE_LOG(LogTemp,Display,TEXT("CITY_INPUT registered=%d"),Registered);}
}
void UnregisterCityMaterialInput()
{if(CityInput.IsValid()&&FSlateApplication::IsInitialized())FSlateApplication::Get().UnregisterInputPreProcessor(CityInput);CityInput.Reset();}
#endif
