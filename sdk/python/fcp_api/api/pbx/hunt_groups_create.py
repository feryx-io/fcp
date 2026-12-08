from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.hunt_group_request import HuntGroupRequest
from ...models.hunt_group_response import HuntGroupResponse
from typing import cast



def _get_kwargs(
    *,
    body: HuntGroupRequest,

) -> dict[str, Any]:
    headers: dict[str, Any] = {}


    

    

    _kwargs: dict[str, Any] = {
        "method": "post",
        "url": "/api/v1/hunt-groups",
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | HuntGroupResponse:
    if response.status_code == 201:
        response_201 = HuntGroupResponse.from_dict(response.json())



        return response_201

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | HuntGroupResponse]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: AuthenticatedClient | Client,
    body: HuntGroupRequest,

) -> Response[ErrorResponse | HuntGroupResponse]:
    """ POST /api/v1/hunt-groups — 409 when its number is taken.

    Args:
        body (HuntGroupRequest): What a hunt group is written as; a `PUT` replaces it whole.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | HuntGroupResponse]
     """


    kwargs = _get_kwargs(
        body=body,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    *,
    client: AuthenticatedClient | Client,
    body: HuntGroupRequest,

) -> ErrorResponse | HuntGroupResponse | None:
    """ POST /api/v1/hunt-groups — 409 when its number is taken.

    Args:
        body (HuntGroupRequest): What a hunt group is written as; a `PUT` replaces it whole.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | HuntGroupResponse
     """


    return sync_detailed(
        client=client,
body=body,

    ).parsed

async def asyncio_detailed(
    *,
    client: AuthenticatedClient | Client,
    body: HuntGroupRequest,

) -> Response[ErrorResponse | HuntGroupResponse]:
    """ POST /api/v1/hunt-groups — 409 when its number is taken.

    Args:
        body (HuntGroupRequest): What a hunt group is written as; a `PUT` replaces it whole.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | HuntGroupResponse]
     """


    kwargs = _get_kwargs(
        body=body,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    *,
    client: AuthenticatedClient | Client,
    body: HuntGroupRequest,

) -> ErrorResponse | HuntGroupResponse | None:
    """ POST /api/v1/hunt-groups — 409 when its number is taken.

    Args:
        body (HuntGroupRequest): What a hunt group is written as; a `PUT` replaces it whole.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | HuntGroupResponse
     """


    return (await asyncio_detailed(
        client=client,
body=body,

    )).parsed
