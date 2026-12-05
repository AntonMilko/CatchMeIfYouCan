#include "CityBuildingMaterialLibrary.h"
#include "CityInstanceBatchActor.h"
#include "Components/HierarchicalInstancedStaticMeshComponent.h"
#include "Materials/MaterialInterface.h"
#if WITH_EDITOR
#include "Editor.h"
#include "EngineUtils.h"
#include "Engine/StaticMesh.h"
#include "Misc/FileHelper.h"
#include "ScopedTransaction.h"
#include "Json.h"
#endif

ACityBuildingMaterialState::ACityBuildingMaterialState()
{
    PrimaryActorTick.bCanEverTick=false;
#if WITH_EDITORONLY_DATA
    bIsEditorOnlyActor=true;bHiddenEd=true;
#endif
}
#if WITH_EDITOR
namespace CityMaterials
{
static ACityBuildingMaterialState* State(UWorld* W)
{
    for(TActorIterator<ACityBuildingMaterialState> It(W);It;++It)return *It;
    auto* S=Cast<ACityBuildingMaterialState>(GEditor->AddActor(W->GetCurrentLevel(),ACityBuildingMaterialState::StaticClass(),FTransform::Identity));
    S->SetActorLabel(TEXT("SPB_BuildingMaterialOverrides"));S->SetFolderPath(TEXT("SPB_Optimized/EditorData"));return S;
}
static bool Valid(ACityInstanceBatchActor* A)
{return IsValid(A)&&IsValid(A->Instances)&&!A->ActorHasTag(TEXT("SPB_QUARANTINED_SOURCE"))&&A->bBuildingIdsInitialized&&A->BuildingIds.Num()==A->Instances->GetInstanceCount();}
static void Recenter(ACityInstanceBatchActor* A)
{
    auto* C=A->Instances.Get();FBox B(ForceInit);TArray<FTransform> World;
    for(int32 I=0;I<C->GetInstanceCount();++I){FTransform T;C->GetInstanceTransform(I,T,true);World.Add(T);B+=C->GetStaticMesh()->GetBoundingBox().TransformBy(T);}
    if(!B.IsValid)return;
    A->SetActorLocation(B.GetCenter());A->SetPivotOffset(FVector::ZeroVector);
    for(int32 I=0;I<World.Num();++I)C->UpdateInstanceTransform(I,World[I],true,I==World.Num()-1,true);
    C->BuildTreeIfOutdated(false,true);
}
static FString Apply(UWorld* W,FName Id,UMaterialInterface* Material)
{
    if(!W||W->WorldType!=EWorldType::Editor)return TEXT("ERROR: Stop Play mode before editing building materials");
    if(!Material->CheckMaterialUsage(MATUSAGE_InstancedStaticMeshes))return TEXT("ERROR: Material does not support instanced static meshes");
    TArray<ACityInstanceBatchActor*> Sources;
    for(TActorIterator<ACityInstanceBatchActor> It(W);It;++It)
        if(Valid(*It)&&It->BuildingIds.Contains(Id))Sources.Add(*It);
    if(Sources.IsEmpty())return TEXT("ERROR: Building identity not found");
    // Gather before mutation, so a modular house spanning several cells/meshes is atomic.
    const FScopedTransaction Transaction(NSLOCTEXT("CityMaterials","Apply","Assign material to building"));
    auto* Ledger=State(W);Ledger->Modify();Ledger->Overrides.Add(Id,Material);Ledger->MarkPackageDirty();
    int32 Moved=0;TSet<ACityInstanceBatchActor*> Touched;
    for(auto* Source:Sources)
    {
        auto* C=Source->Instances.Get();
        if(C->GetMaterial(0)==Material)continue;
        ACityInstanceBatchActor* Target=nullptr;
        for(TActorIterator<ACityInstanceBatchActor> It(W);It;++It)
            if(*It!=Source&&Valid(*It)&&It->SourceCell==Source->SourceCell&&It->Instances->GetStaticMesh()==C->GetStaticMesh()&&It->Instances->GetMaterial(0)==Material){Target=*It;break;}
        if(!Target)
        {
            Target=Cast<ACityInstanceBatchActor>(GEditor->AddActor(W->GetCurrentLevel(),ACityInstanceBatchActor::StaticClass(),Source->GetActorTransform()));
            if(!Target)return TEXT("ERROR: Cannot create material group");
            // AddActor's editor placement path can discard scale. Keep reflections on
            // the component, since mirrored per-instance scales break HISM culling.
            Target->SetActorTransform(Source->GetActorTransform());
            Target->SourceCell=Source->SourceCell;Target->bBuildingIdsInitialized=true;
            Target->Tags=Source->Tags;Target->Tags.AddUnique(TEXT("SPB_MATERIAL_VARIANT"));
            Target->SetFolderPath(TEXT("SPB_Optimized/BuildingMaterials"));
            Target->SetActorLabel(TEXT("SPB_Material_")+Source->SourceCell+TEXT("_")+Material->GetName()+TEXT("_")+C->GetStaticMesh()->GetName()+TEXT("_")+Target->GetName());
            Target->Instances->SetStaticMesh(C->GetStaticMesh());Target->Instances->SetMaterial(0,Material);
            Target->Instances->SetCollisionProfileName(C->GetCollisionProfileName());Target->Instances->SetCollisionEnabled(C->GetCollisionEnabled());
            Target->Instances->SetCullDistances(C->InstanceStartCullDistance,C->InstanceEndCullDistance);
            Target->Instances->CastShadow=C->CastShadow;Target->Instances->bCastDynamicShadow=C->bCastDynamicShadow;
        }
        Source->Modify();C->SetFlags(RF_Transactional);C->Modify();Target->Modify();Target->Instances->SetFlags(RF_Transactional);Target->Instances->Modify();
        TArray<FTransform> Keep;TArray<FName> KeepIds;
        for(int32 I=0;I<C->GetInstanceCount();++I)
        {
            FTransform T;C->GetInstanceTransform(I,T,false);
            if(Source->BuildingIds[I]==Id)
            {
                FTransform World;C->GetInstanceTransform(I,World,true);
                Target->Instances->AddInstance(World,true);Target->BuildingIds.Add(Id);++Moved;
            }
            else{Keep.Add(T);KeepIds.Add(Source->BuildingIds[I]);}
        }
        // Rebuild only affected batches. This avoids RemoveAtSwap corrupting identity indices.
        C->ClearInstances();C->AddInstances(Keep,false,false,false);Source->BuildingIds=MoveTemp(KeepIds);
        Source->MarkPackageDirty();Target->MarkPackageDirty();Touched.Add(Source);Touched.Add(Target);
    }
    for(auto* A:Touched)Recenter(A);
    // Keep empty original batches for stable source mapping; unused variants can disappear.
    for(auto* A:Touched)if(A->Instances->GetInstanceCount()==0&&A->ActorHasTag(TEXT("SPB_MATERIAL_VARIANT")))W->EditorDestroyActor(A,true);
    W->MarkPackageDirty();GEditor->RedrawLevelEditingViewports();
    return FString::Printf(TEXT("OK: building %s, %d parts assigned"),*Id.ToString(),Moved);
}
}
#endif

FString UCityBuildingMaterialLibrary::InitializeBuildingIds(const FString& SourceIndexFile,bool bReapplyOverrides)
{
#if WITH_EDITOR
    UWorld* W=GEditor->GetEditorWorldContext().World();if(!W)return TEXT("ERROR: No world");
    FString Text;if(!FFileHelper::LoadFileToString(Text,*SourceIndexFile))return TEXT("ERROR: Source identity file missing");
    TMap<FString,ACityInstanceBatchActor*> ByLabel;TSet<ACityInstanceBatchActor*> New;
    for(TActorIterator<ACityInstanceBatchActor> It(W);It;++It)
    {
        if(It->bBuildingIdsInitialized)
        {if(It->BuildingIds.Num()!=It->Instances->GetInstanceCount())return TEXT("ERROR: Instance identity count changed outside city tools");}
        else{It->Modify();It->BuildingIds.SetNum(It->Instances->GetInstanceCount());New.Add(*It);}
        It->Instances->bHasPerInstanceHitProxies=true;It->Instances->MarkRenderStateDirty();ByLabel.Add(It->GetActorLabel(),*It);
    }
    TArray<FString> Lines;Text.ParseIntoArrayLines(Lines,false);int32 Assigned=0;
    TMap<FName,FName> LegacyIds;
    for(const FString& Line:Lines)
    {
        if(Line.TrimStartAndEnd().IsEmpty())continue;
        TSharedPtr<FJsonObject> J;if(!FJsonSerializer::Deserialize(TJsonReaderFactory<>::Create(Line),J,FJsonSerializer::EFlags::StoreNumbersAsStrings))return TEXT("ERROR: Invalid identity JSONL");
        int64 GeometryId,ModelId;
        if(!J->TryGetNumberField(TEXT("geometry_id"),GeometryId)||!J->TryGetNumberField(TEXT("model_id"),ModelId))return TEXT("ERROR: Invalid 64-bit source identity");
        const FString Source=J->GetStringField(TEXT("source"));
        const FName Exact(*FString::Printf(TEXT("%s|%lld|%lld"),*Source,GeometryId,ModelId));
        const FName Legacy(*FString::Printf(TEXT("%s|%lld|%lld"),*Source,static_cast<int64>(J->GetNumberField(TEXT("geometry_id"))),static_cast<int64>(J->GetNumberField(TEXT("model_id")))));
        if(const auto* Previous=LegacyIds.Find(Legacy);Previous&&*Previous!=Exact)return TEXT("ERROR: Ambiguous legacy source identity; rebuild original batches before initializing");
        LegacyIds.Add(Legacy,Exact);
        FString Label=TEXT("SPB_")+J->GetStringField(TEXT("cell"))+TEXT("_")+J->GetStringField(TEXT("mesh"));auto** Found=ByLabel.Find(Label);
        if(!Found||!New.Contains(*Found))continue;
        int32 I=J->GetIntegerField(TEXT("instance_index"));auto* A=*Found;
        if(!A->BuildingIds.IsValidIndex(I))return TEXT("ERROR: Identity index mismatch");
        A->BuildingIds[I]=Exact;++Assigned;
    }
    for(auto* A:New){if(A->BuildingIds.Contains(NAME_None))return TEXT("ERROR: Some instances have no source identity");A->bBuildingIdsInitialized=true;A->MarkPackageDirty();}
    auto* Ledger=CityMaterials::State(W);
    // Upgrade earlier maps without relying on indices, which material regrouping changes.
    for(TActorIterator<ACityInstanceBatchActor> It(W);It;++It)
    {
        bool Changed=false;
        for(FName& Id:It->BuildingIds)if(const FName* Exact=LegacyIds.Find(Id);Exact&&*Exact!=Id)
        {if(!Changed)It->Modify();Id=*Exact;Changed=true;}
        if(Changed)It->MarkPackageDirty();
    }
    TMap<FName,TSoftObjectPtr<UMaterialInterface>> Upgraded;
    for(const auto& Pair:Ledger->Overrides)
    {const FName* Exact=LegacyIds.Find(Pair.Key);Upgraded.Add(Exact?*Exact:Pair.Key,Pair.Value);}
    Ledger->Modify();Ledger->Overrides=MoveTemp(Upgraded);Ledger->MarkPackageDirty();
    if(bReapplyOverrides)
    {
        const auto Copy=Ledger->Overrides;
        for(const auto& Pair:Copy)if(auto* Material=Pair.Value.LoadSynchronous())CityMaterials::Apply(W,Pair.Key,Material);
    }
    return FString::Printf(TEXT("OK: %d building-part identities initialized"),Assigned);
#else
    return TEXT("ERROR: Editor only");
#endif
}
FString UCityBuildingMaterialLibrary::ApplyBuildingMaterial(ACityInstanceBatchActor* Actor,int32 InstanceIndex,UMaterialInterface* Material)
{
#if WITH_EDITOR
    if(!Material||!CityMaterials::Valid(Actor)||!Actor->BuildingIds.IsValidIndex(InstanceIndex))return TEXT("ERROR: Building identities unavailable; initialize city metadata first");
    return CityMaterials::Apply(Actor->GetWorld(),Actor->BuildingIds[InstanceIndex],Material);
#else
    return TEXT("ERROR: Editor only");
#endif
}
FString UCityBuildingMaterialLibrary::DescribeBuilding(const FString& BuildingId)
{
#if WITH_EDITOR
    UWorld* W=GEditor->GetEditorWorldContext().World();TArray<TSharedPtr<FJsonValue>> Parts;int32 Total=0;
    for(TActorIterator<ACityInstanceBatchActor> It(W);It;++It)
    {
        Total+=It->Instances->GetInstanceCount();if(!CityMaterials::Valid(*It))continue;
        for(int32 I=0;I<It->BuildingIds.Num();++I)if(It->BuildingIds[I].ToString()==BuildingId)
        {
            TSharedPtr<FJsonObject> J=MakeShared<FJsonObject>();J->SetStringField(TEXT("actor"),It->GetActorLabel());J->SetNumberField(TEXT("index"),I);
            J->SetStringField(TEXT("mesh"),It->Instances->GetStaticMesh()->GetPathName());J->SetStringField(TEXT("material"),GetPathNameSafe(It->Instances->GetMaterial(0)));
            FTransform T;It->Instances->GetInstanceTransform(I,T,true);TArray<TSharedPtr<FJsonValue>> Points;
            for(FVector P:TArray<FVector>{FVector::ZeroVector,FVector(50,0,0),FVector(0,50,0),FVector(0,0,50)})
            {P=T.TransformPosition(P);Points.Add(MakeShared<FJsonValueArray>(TArray<TSharedPtr<FJsonValue>>{MakeShared<FJsonValueNumber>(P.X),MakeShared<FJsonValueNumber>(P.Y),MakeShared<FJsonValueNumber>(P.Z)}));}
            J->SetArrayField(TEXT("world_points"),Points);Parts.Add(MakeShared<FJsonValueObject>(J));
        }
    }
    auto Root=MakeShared<FJsonObject>();Root->SetStringField(TEXT("building_id"),BuildingId);Root->SetNumberField(TEXT("total_world_instances"),Total);Root->SetArrayField(TEXT("parts"),Parts);
    FString Result;auto Writer=TJsonWriterFactory<>::Create(&Result);FJsonSerializer::Serialize(Root,Writer);return Result;
#else
    return TEXT("{}");
#endif
}
