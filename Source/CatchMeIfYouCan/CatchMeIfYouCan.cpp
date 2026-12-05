// Fill out your copyright notice in the Description page of Project Settings.

#include "CatchMeIfYouCan.h"
#include "Modules/ModuleManager.h"
#include "CityBuildingMaterialLibrary.h"
#include "Misc/CoreDelegates.h"

class FCatchMeIfYouCanModule : public FDefaultGameModuleImpl
{
public:
    virtual void StartupModule()override
    {
        FDefaultGameModuleImpl::StartupModule();
#if WITH_EDITOR
        RegisterCityMaterialInput();
        FCoreDelegates::GetOnPostEngineInit().AddRaw(this,&FCatchMeIfYouCanModule::OnEditorReady);
#endif
    }
    virtual void ShutdownModule()override
    {
#if WITH_EDITOR
        FCoreDelegates::GetOnPostEngineInit().RemoveAll(this);UnregisterCityMaterialInput();
#endif
        FDefaultGameModuleImpl::ShutdownModule();
    }
#if WITH_EDITOR
    void OnEditorReady(){RegisterCityMaterialInput();}
#endif
};
IMPLEMENT_PRIMARY_GAME_MODULE(FCatchMeIfYouCanModule,CatchMeIfYouCan,"CatchMeIfYouCan");
