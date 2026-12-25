"""Scores a lead from 0 to 100 so a workflow can branch on the grade."""

SENIOR_TITLES = ("chief", "ceo", "cto", "director", "head", "vp")


def main(event):
    fields = event["inputFields"]
    title = fields.get("jobtitle", "").lower().split()
    score = 0

    if any(word in SENIOR_TITLES for word in title):
        score += 40
    score += min(int(fields.get("employees") or 0) // 10, 30)
    score += min(int(fields.get("page_views") or 0) * 3, 30)

    grade = "hot" if score >= 70 else "warm" if score >= 40 else "cold"
    print(f"Lead {event['object']['objectId']}: {score} ({grade})")

    return {"outputFields": {"score": score, "grade": grade}}
