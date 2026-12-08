from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast
import datetime

if TYPE_CHECKING:
  from ..models.code_rule_body import CodeRuleBody





T = TypeVar("T", bound="AccountCodePolicyResponse")



@_attrs_define
class AccountCodePolicyResponse:
    """ Which of the tenant's calls ask for which codes.

        Attributes:
            tenant_id (str):
            cmc (CodeRuleBody): When one kind of code is asked for.
            fac (CodeRuleBody): When one kind of code is asked for.
            updated_at (datetime.datetime):
     """

    tenant_id: str
    cmc: CodeRuleBody
    fac: CodeRuleBody
    updated_at: datetime.datetime
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.code_rule_body import CodeRuleBody # noqa: PLC0415
        tenant_id = self.tenant_id

        cmc = self.cmc.to_dict()

        fac = self.fac.to_dict()

        updated_at = self.updated_at.isoformat()


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "tenant_id": tenant_id,
            "cmc": cmc,
            "fac": fac,
            "updated_at": updated_at,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.code_rule_body import CodeRuleBody # noqa: PLC0415
        d = dict(src_dict)
        tenant_id = d.pop("tenant_id")

        cmc = CodeRuleBody.from_dict(d.pop("cmc"))




        fac = CodeRuleBody.from_dict(d.pop("fac"))




        updated_at = datetime.datetime.fromisoformat(d.pop("updated_at"))




        account_code_policy_response = cls(
            tenant_id=tenant_id,
            cmc=cmc,
            fac=fac,
            updated_at=updated_at,
        )


        account_code_policy_response.additional_properties = d
        return account_code_policy_response

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
