"""Make the verification note from local logs and the archived release QA summary."""
from pathlib import Path
import sys,os,re
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contrasts import *
from tables import name

COMP=D/"compatibility"
FILES={"splits37":"훈련·검증·시험 격리","test37-check_metrology":"개수·크기·개체 지표","test37-check_size":"크기 구간과 단위",
       "test37-check_fieldwork":"시야 통합과 비교","test37-v34-check_predict":"확률과 타일 결합","test37-local-check":"오프라인 학습·재개·시험"}


def main():
    _,token=locked()
    doc=get(COMP/"compat.json")
    assert doc["token"]==token
    checked(doc["inputs"])
    prev=get(OLD/"qa.json")
    paths=[COMP/"compat.json",Path(__file__).resolve(),OLD/"qa.json"]
    runs=[];counts={}
    for key,task in FILES.items():
        f=OUT/(key+".log");paths.append(f)
        s=read(f)
        m=re.search(r"Ran (\d+) tests in ([0-9.]+)s",s)
        assert m and s.rstrip().endswith("OK")
        n=int(m[1]);counts[key]=n
        runs.append([task,n,fmt(float(m[2]),3),f.name])
    f=OUT/"flow37.log"
    paths.append(f);s=read(f)
    m=re.search(r"test result: ok\. (\d+) passed; 0 failed; 0 ignored;.*?finished in ([0-9.]+)s",s)
    assert m
    counts["flow37"]=int(m[1])
    runs.append(["Rust 세션과 분석 결과",m[1],fmt(float(m[2]),3),f.name])
    restore=doc["restore"]
    samples=doc["archive"]
    arms=doc["models"]["arms"]
    assert restore["rollback"]and samples["zip_unchanged"]and samples["restricted_pixel_extraction"]
    assert samples["ui"]==dict(imported=4,individual=4,split=["train","tune","tune","test"],duplicate=True,leak=True,truncated=True)
    assert len(arms)==13 and len(restore["tested"])==5
    assert doc["models"]["incompatible_V"]=="ValueError"
    rows=[[NAMES_REAL[t],r["sha"][:14],r["route"],"확인"if r["compat"]else"—"]for t,r in restore["tested"].items()]
    fresh=[[n["model"],n["channels"],fmt(n["cut"]),fmt(n["bytes"]/2**20),n["sha"][:14]]for n in arms.values()]
    confirm=restore["tested"]["cu33"]
    assert confirm["sha"]==read(ROOT/"models/cu-0.4.33/final.sha256").strip()
    summary=[
       "# 기존 프로그램과 연구용 모델의 호환성",
       "**운영 설정과 배포본은 그대로 유지한다.** 0.4.33은 이번 연구의 제품 기준이다. 0.4.34~37은 연구용 디렉터리에서만 실행한다. 새 가중치가 기존 앱의 체크포인트 목록에 등록되거나 시작 모델로 선택되는 변경은 하지 않았다.",
       "## 기존 작업을 다시 열 수 있는 범위",
       "기존 프로그램의 저장 단위는 편집기 샘플 ZIP, 통합 데이터셋 ZIP, 라벨·검토 정보와 모델 파일이다. 프로그램의 이전 형식을 쓰는 합성 예제 4개를 별도 임시 폴더에 만들었다. 실제 사용자의 작업 폴더와 사내 프로젝트 파일은 열지 않았다. 창 배치·진행 중 UI 상태 등을 한 번에 복원하는 별도 프로젝트 파일은 확인하지 못했다.",
       "- 기존 편집기 JS의 readReviewedSamples와 Python의 unpack_reviewed_zip을 수정 없이 호출했다. 개별 4개와 통합 1개를 열어 훈련 1·검증 2·시험 1의 분할, 원본, ROI, 32비트 번호, 약경계 및 메타데이터를 비교했다. 통합본에서 다시 꺼낸 샘플은 원래 ZIP의 각 구성 파일과 바이트가 같았다.",
       "- 같은 샘플 중복, 같은 다이의 다른 분할, 잘린 ZIP을 거부했다. 훈련용으로 열면 시험 화소와 라벨을 추출하지 않았고, 시험용으로 열면 개발 자료 화소와 라벨을 추출하지 않았다. 원래 통합본 해시는 보존됐다.",
       "- Rust 세션에서 시료 종류, 화소 크기 확인, ROI 수정 때의 선택 재처리, 결정립과 접합면 분석에서 최종 결과와 보고서까지 세 가지 흐름이 통과했다. 이번 검사는 저장 형식과 처리 모듈을 대상으로 했다. 실제 사용자가 저장한 모든 버전의 프로젝트 호환성은 미확인이다.",
       "## 이전 가중치와 복구",
       "서로 다른 파일을 기존 CPU 로더로 열어 같은 합성 영상의 전체 경로를 실행했다. 순서는 0.4.33, 초기 R3, 0.4.31, 0.4.32, 사진 전용, 다시 0.4.33이었다. 다른 버전을 거친 후 첫 0.4.33의 DS 확률과 결정립 번호가 각각 바이트 단위로 일치했다. 아래 경로는 이 작은 합성 입력에만 해당한다.",
       table(["모델","SHA-256 앞 14자리","이 예제에서의 경로","R3 쌍 병합 호환"],rows,3),
       f"복구용 0.4.33은 dist/cu-0.4.33/cu-grain-0.4.33-final.pt다. 전체 SHA-256은 {confirm['sha']}이다. 입력이 달라지면 주어진 경로를 다시 판단한다.",
       "## 새 체크포인트 읽기",
       "전용 로더로 파일 지문, 구조·회차·문턱 또는 학습 설정, 파라미터 이름·크기를 대조하고 CPU에서 192×192 px 모의 영상의 유한한 확률 범위를 검사했다. 첫 시드 대표 13개다. V는 9개 출력을 가진 사진용 연구 모델이고 T는 13개 출력의 합성 모델이다. V 파일을 기존 앱의 학습 모델 로더에 넘기자 호환되지 않아 거부했다.",
       table(["연구 모델","출력 수","단독 문턱","파일 MiB","SHA-256 앞 14자리"],fresh),
       "위 문턱은 단독 유역분할에 사용하는 값이다. V 보강과 임시 라벨 결합은 경계 확률을 기존 확률과 결합한 다음 원래 영역 쌍 병합을 사용한다. 연결망 T는 전용 영역 분류기와 함께 쓴다. 이름 변경만으로 형식을 바꿀 수 없다. V 가중치 자체만 추가하면 약 "+fmt(arms["V"]["bytes"]/2**20)+" MiB가 늘어나며 실제 앱을 새로 패키징했을 때의 전체 증가량은 미확인이다.",
       "## 검증 기록과 범위",
       table(["점검","통과","실행 초","target/cu-study 로그"],runs),
       f"이번 단계의 집중 회귀 검사는 {sum(counts.values())}개 통과했다. 이와 별도로 앞선 0.4.33의 QA 기록에서 Rust {prev['rust']:,}개 통과·{prev['rust_ignored']}개 제외, Python 검색 {prev['unittest33-all']}개 중 {prev['python_skipped_before_opt_in']}개 선택 실행 조건으로 제외, 별도 CPU 평가 {prev['test-release-cpu']}개와 CUDA 연속 학습 검증 {prev['transfer33']}개, CLI {prev['cli_check']}개를 확인했다. 중복될 수 있어 합산하지 않았다.",
       "오프라인 연구 흐름의 임시 합성 예제로 라벨의 출처, 축소·반전 중복, 부분 라벨, 잘못된 테스트 라벨, 중단 후 최적화 상태와 교사 복원, 미중단 대조, 가중치 추가 학습, 이전 가중치 보존, 손상 거부, 잠금 전 시험 거부를 확인했다. 기존 0.4.33의 새 학습을 강제로 종료하지 않았다. 임의 시점에서 앱이 비정상 종료된 후 전체 UI와 학습 상태의 복구는 미확인이다.",
       "## 운영과 이전 상태로 돌아가기",
       "1. 현재 운영본은 이 연구를 실행하기 전 경로로 시작한다. 복구 대상이 기존 0.4.32이면 그대로 보관한 dist/cu-pad-grain-0.4.32.exe와 그 버전의 기존 체크포인트를 사용한다. 원래 사용했던 설정과 파일을 그대로 둔다.",
       "2. 0.4.33을 별도로 검증하려면 해당 버전의 실행 파일과 검증한 가중치를 함께 사용한다. 버전 사이에 체크포인트를 복사해 덮어쓰지 않는다. 0.4.33용 사전 지정 파일이 없으면 임의의 다른 모델을 자동 선택하지 않는지 확인했다.",
       "3. 연구 폴더로 실행한 오프라인 검증은 원래 기록한 폴더와 해시를 기준으로 되돌린다. 이전 모델을 지정해 고정된 검증 표본의 확률, 검수 경계와 개수를 비교한 뒤 작업을 재개한다. [사내 사용 예](../local/README.md)에서 경로 선택과 잠금 절차를 확인할 수 있다.",
       "4. 확인은 로컬 파일과 기존 실행 환경으로 수행했다. 방화벽, 네트워크 패킷, 실제 사내 보안 환경과 생산 장치의 인증 범위는 이 연구에서 점검하지 않았다.",
       "[실행 시간과 메모리](OPERATION.md) · [재현 순서](../REPLAY.md) · [0.4.33 검증](../../../docs/0.4.33-검증-결과.md) · [데이터셋 안내](../../../docs/데이터-분할과-ECD.md)"]
    save(HERE/"v37/COMPATIBILITY.md",summary)
    put(COMP/"checked.json",dict(inputs=signature(paths),token=token,checks=counts,old=len(rows),research=len(arms)))
    print(sum(counts.values()),"passed, release and research checkpoints",len(rows),len(fresh))


if __name__=="__main__":main()
